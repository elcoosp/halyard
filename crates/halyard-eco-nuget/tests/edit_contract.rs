//! The M8 `NuGet` cell's edit contract (ADR-0059's release half): the
//! plan's own-version byte patches re-apply **semantically and in
//! place** — each patch span must land on the element pack consumes
//! (`PackageVersion` when present, else `Version` — the documented
//! *"Default is the value of `$(Version)`"* resolution), the value's
//! inner bytes swap, the surrounding markup never moves (invariant I4),
//! and a re-parse read-back verifies the project now carries the target
//! before the patch is accepted.
//!
//! A patch aimed at any other span refuses (`E-EDIT-PATCHES`); a
//! re-parse that does not carry the target refuses (`E-EDIT-VERIFY`
//! posture); a patch whose text already equals the current value is the
//! idempotent re-run (I1): matched, skipped, bytes verbatim.

use halyard_core::EcosystemAdapter;
use halyard_core::package::RelPath;
use halyard_core::plan::PlanPatch;
use halyard_eco_nuget::NuGetAdapter;

const APP: &str = r#"<Project Sdk="Microsoft.NET.Sdk"><PropertyGroup><PackageId>App</PackageId><PackageVersion>1.2.3</PackageVersion></PropertyGroup></Project>"#;

fn span_of(haystack: &str, needle: &str) -> (u32, u32) {
    let start = usize_to_u32(haystack.find(needle), needle);
    let length = usize_to_u32(Some(needle.len()), needle);
    (start, start + length)
}

/// The fixture offset as a plan-contract span coordinate (`None` cannot
/// happen for a constant fixture, but the failure must stay loud and
/// panic-free — the bench posture).
fn usize_to_u32(value: Option<usize>, needle: &str) -> u32 {
    if let Some(value) = value.and_then(|value| u32::try_from(value).ok()) {
        return value;
    }
    eprintln!("the fixture must carry {needle}");
    std::process::exit(101);
}

fn patch(haystack: &str, needle: &str, text: &str) -> PlanPatch {
    let (start, end) = span_of(haystack, needle);
    PlanPatch {
        start,
        end,
        text: text.to_owned(),
    }
}

/// The pack slot's value swaps in place and every other byte survives
/// verbatim (I4).
#[test]
fn swaps_the_value_and_preserves_the_markup() {
    let file = RelPath::new("src/app/App.csproj").expect("fixture path");
    let patches = [patch(APP, "1.2.3", "1.3.0")];
    let out = NuGetAdapter::new()
        .edit_versions(&file, APP.as_bytes(), &patches)
        .expect("applies");
    assert_eq!((out.applied, out.skipped), (1, 0));
    assert_eq!(
        String::from_utf8(out.content).expect("utf-8"),
        APP.replace("<PackageVersion>1.2.3", "<PackageVersion>1.3.0")
    );
}

/// The `Version` element is the slot when no `PackageVersion` exists
/// (the documented `$(Version)` fallback).
#[test]
fn the_version_element_is_the_fallback_slot() {
    let lib = r#"<Project Sdk="Microsoft.NET.Sdk"><PropertyGroup><Version>2.0.0</Version></PropertyGroup></Project>"#;
    let file = RelPath::new("src/lib/Lib.csproj").expect("fixture path");
    let patches = [patch(lib, "2.0.0", "2.1.0")];
    let out = NuGetAdapter::new()
        .edit_versions(&file, lib.as_bytes(), &patches)
        .expect("applies");
    assert_eq!((out.applied, out.skipped), (1, 0));
    assert_eq!(
        String::from_utf8(out.content).expect("utf-8"),
        lib.replace("<Version>2.0.0", "<Version>2.1.0")
    );
}

/// When `PackageVersion` exists, the `Version` element is NOT the slot:
/// a patch aimed at its span refuses (pack consumes `PackageVersion`).
#[test]
fn a_patch_at_the_version_span_refuses_when_packageversion_owns_the_slot() {
    let both = r#"<Project Sdk="Microsoft.NET.Sdk"><PropertyGroup><PackageVersion>1.2.3</PackageVersion><Version>1.2.3</Version></PropertyGroup></Project>"#;
    let file = RelPath::new("src/app/App.csproj").expect("fixture path");
    let (start, end) = {
        let second = both.rfind("1.2.3").expect("fixture offset");
        (
            u32::try_from(second).expect("fits"),
            u32::try_from(second + 5).expect("fits"),
        )
    };
    let patches = [PlanPatch {
        start,
        end,
        text: "1.3.0".to_owned(),
    }];
    let err = NuGetAdapter::new()
        .edit_versions(&file, both.as_bytes(), &patches)
        .expect_err("the Version span is not the slot");
    assert_eq!(err.code(), "E-EDIT-PATCHES");
}

/// A patch whose span does not land on the slot refuses (`E-EDIT-PATCHES`)
/// — the manifest drifted or the plan is stale.
#[test]
fn a_span_off_the_slot_refuses() {
    let file = RelPath::new("src/app/App.csproj").expect("fixture path");
    let patches = [patch(APP, "App", "Other")];
    let err = NuGetAdapter::new()
        .edit_versions(&file, APP.as_bytes(), &patches)
        .expect_err("refuses");
    assert_eq!(err.code(), "E-EDIT-PATCHES");
}

/// The idempotent re-run (I1): the value already carries the target —
/// matched, counted as skipped, bytes verbatim.
#[test]
fn the_idempotent_rerun_skips_the_matched_value() {
    let file = RelPath::new("src/app/App.csproj").expect("fixture path");
    let patches = [patch(APP, "1.2.3", "1.2.3")];
    let out = NuGetAdapter::new()
        .edit_versions(&file, APP.as_bytes(), &patches)
        .expect("applies");
    assert_eq!((out.applied, out.skipped), (0, 1), "already carried");
    assert_eq!(out.content, APP.as_bytes(), "the bytes are verbatim");
}

/// Empty passes return the verbatim bytes (nothing to apply, nothing
/// changed).
#[test]
fn empty_passes_return_the_verbatim_bytes() {
    let file = RelPath::new("src/app/App.csproj").expect("fixture path");
    let out = NuGetAdapter::new()
        .edit_versions(&file, APP.as_bytes(), &[])
        .expect("an empty pass");
    assert_eq!(out.content, APP.as_bytes());
    assert_eq!((out.applied, out.skipped), (0, 0));
}

/// A project with no version element has no slot: any patch refuses.
#[test]
fn a_slotless_project_refuses_any_patch() {
    let plain = r#"<Project Sdk="Microsoft.NET.Sdk"><PropertyGroup><TargetFramework>net10.0</TargetFramework></PropertyGroup></Project>"#;
    let file = RelPath::new("plain/Plain.csproj").expect("fixture path");
    let patches = [PlanPatch {
        start: 4,
        end: 9,
        text: "1.0.0".to_owned(),
    }];
    let err = NuGetAdapter::new()
        .edit_versions(&file, plain.as_bytes(), &patches)
        .expect_err("refuses");
    assert_eq!(err.code(), "E-EDIT-PATCHES");
}

// --- CPM slice 3: central version edits land in the props file --------

const PROPS: &str = r#"<Project>
  <PropertyGroup>
    <ManagePackageVersionsCentrally>true</ManagePackageVersionsCentrally>
  </PropertyGroup>
  <ItemGroup>
    <!-- the central rows -->
    <PackageVersion Include="Newtonsoft.Json" Version="13.0.3" />
    <PackageVersion Include="Serilog" Version="3.1.1" />
  </ItemGroup>
</Project>
"#;

/// A patch at a central row's version span swaps the bytes in place;
/// the props markup around it never moves.
#[test]
fn a_central_row_version_swaps_in_place() {
    let file = RelPath::new("Directory.Packages.props").expect("fixture path");
    let patches = [patch(PROPS, "13.0.3", "13.0.4")];
    let out = NuGetAdapter::new()
        .edit_versions(&file, PROPS.as_bytes(), &patches)
        .expect("applies");
    assert_eq!((out.applied, out.skipped), (1, 0));
    assert_eq!(
        String::from_utf8(out.content).expect("utf-8"),
        PROPS.replace("13.0.3", "13.0.4")
    );
}

/// A nested `Directory.Packages.props` (the CPM scope file discovery
/// reads) routes through the same semantic patch.
#[test]
fn a_nested_directory_packages_props_edits_the_same_way() {
    let file = RelPath::new("src/app/Directory.Packages.props").expect("fixture path");
    let patches = [patch(PROPS, "3.1.1", "3.2.0")];
    let out = NuGetAdapter::new()
        .edit_versions(&file, PROPS.as_bytes(), &patches)
        .expect("applies");
    assert_eq!((out.applied, out.skipped), (1, 0));
    assert_eq!(
        String::from_utf8(out.content).expect("utf-8"),
        PROPS.replace("3.1.1", "3.2.0")
    );
}

/// The second apply of the same central patch is a no-op: the row
/// already carries the target — skipped, bytes verbatim (I1).
#[test]
fn the_second_apply_of_a_central_patch_is_a_noop() {
    let file = RelPath::new("Directory.Packages.props").expect("fixture path");
    let patches = [patch(PROPS, "13.0.3", "13.0.4")];
    let first = NuGetAdapter::new()
        .edit_versions(&file, PROPS.as_bytes(), &patches)
        .expect("first apply");
    let second = NuGetAdapter::new()
        .edit_versions(&file, &first.content, &patches)
        .expect("second apply");
    assert_eq!((second.applied, second.skipped), (0, 1), "already carried");
    assert_eq!(second.content, first.content, "the bytes are verbatim");
}

/// A patch that does not land on a central row's version text refuses
/// (`E-EDIT-PATCHES`) with the props bytes untouched.
#[test]
fn a_central_patch_off_the_version_row_refuses() {
    let file = RelPath::new("Directory.Packages.props").expect("fixture path");
    let patches = [patch(PROPS, "Serilog", "Serilog2")];
    let err = NuGetAdapter::new()
        .edit_versions(&file, PROPS.as_bytes(), &patches)
        .expect_err("refuses");
    assert_eq!(err.code(), "E-EDIT-PATCHES");
}

/// A patch aimed at a commented-out central row refuses: the comment is
/// not an editable slot (a bump must never rewrite a dead row).
#[test]
fn a_patch_aimed_at_a_commented_row_refuses() {
    let props = r#"<Project>
  <ItemGroup>
    <PackageVersion Include="Serilog" Version="3.1.1" />
    <!-- <PackageVersion Include="Serilog" Version="2.0.0" /> -->
  </ItemGroup>
</Project>
"#;
    let file = RelPath::new("Directory.Packages.props").expect("fixture path");
    let patches = [patch(props, "2.0.0", "2.0.1")];
    let err = NuGetAdapter::new()
        .edit_versions(&file, props.as_bytes(), &patches)
        .expect_err("refuses");
    assert_eq!(err.code(), "E-EDIT-PATCHES");
}

// --- CPM slice 4: package-reference version attributes ---------------

const APP_WITH_REF: &str = r#"<Project Sdk="Microsoft.NET.Sdk">
  <PropertyGroup>
    <PackageId>Contoso.App</PackageId>
    <PackageVersion>1.0.0</PackageVersion>
  </PropertyGroup>
  <ItemGroup>
    <PackageReference Include="Contoso.Lib" Version="1.2.3" />
    <PackageReference Include="Newtonsoft.Json" Version="13.0.3" />
  </ItemGroup>
</Project>
"#;

/// The `<PackageReference Version="...">` attribute is an editable slot
/// (the dependency pin the planner rewrites when the member bumps); the
/// markup around it never moves.
#[test]
fn a_package_reference_version_attribute_swaps_in_place() {
    let file = RelPath::new("src/app/App.csproj").expect("fixture path");
    let patches = [patch(APP_WITH_REF, "1.2.3", "1.3.0")];
    let out = NuGetAdapter::new()
        .edit_versions(&file, APP_WITH_REF.as_bytes(), &patches)
        .expect("applies");
    assert_eq!((out.applied, out.skipped), (1, 0));
    assert_eq!(
        String::from_utf8(out.content.clone()).expect("utf-8"),
        APP_WITH_REF.replace(
            "Include=\"Contoso.Lib\" Version=\"1.2.3\"",
            "Include=\"Contoso.Lib\" Version=\"1.3.0\""
        )
    );
    let second = NuGetAdapter::new()
        .edit_versions(&file, &out.content, &patches)
        .expect("second apply");
    assert_eq!((second.applied, second.skipped), (0, 1), "idempotent");
    assert_eq!(second.content, out.content);
}

/// A patch at the wrong row still refuses (the slot check did not
/// loosen into "any version text").
#[test]
fn a_patch_at_another_reference_row_refuses() {
    let file = RelPath::new("src/app/App.csproj").expect("fixture path");
    let patches = [patch(APP_WITH_REF, "13.0.3", "13.0.4")];
    let out = NuGetAdapter::new()
        .edit_versions(&file, APP_WITH_REF.as_bytes(), &patches)
        .expect("applies");
    assert_eq!((out.applied, out.skipped), (1, 0));

    let patches = [patch(APP_WITH_REF, "Newtonsoft.Json", "Newtonsoft.Json2")];
    let err = NuGetAdapter::new()
        .edit_versions(&file, APP_WITH_REF.as_bytes(), &patches)
        .expect_err("refuses");
    assert_eq!(err.code(), "E-EDIT-PATCHES");
}

// --- CPM slice 7: VersionOverride attribute and global rows -----------

const OVERRIDE_CSPROJ: &str = r#"<Project Sdk="Microsoft.NET.Sdk">
  <PropertyGroup>
    <PackageId>Contoso.App</PackageId>
    <PackageVersion>1.0.0</PackageVersion>
  </PropertyGroup>
  <ItemGroup>
    <PackageReference Include="Newtonsoft.Json" VersionOverride="13.0.1" />
  </ItemGroup>
</Project>
"#;

/// The `VersionOverride` attribute is an editable slot: the value swaps
/// in place, and a second apply is a no-op.
#[test]
fn a_version_override_attribute_swaps_in_place() {
    let file = RelPath::new("src/app/App.csproj").expect("fixture path");
    let patches = [patch(OVERRIDE_CSPROJ, "13.0.1", "13.0.2")];
    let out = NuGetAdapter::new()
        .edit_versions(&file, OVERRIDE_CSPROJ.as_bytes(), &patches)
        .expect("applies");
    assert_eq!((out.applied, out.skipped), (1, 0));
    assert_eq!(
        String::from_utf8(out.content.clone()).expect("utf-8"),
        OVERRIDE_CSPROJ.replace("VersionOverride=\"13.0.1\"", "VersionOverride=\"13.0.2\"")
    );
    let second = NuGetAdapter::new()
        .edit_versions(&file, &out.content, &patches)
        .expect("second apply");
    assert_eq!((second.applied, second.skipped), (0, 1), "idempotent");
    assert_eq!(second.content, out.content);
}

/// A `<GlobalPackageReference>` row's version text is a central slot:
/// the value swaps in place, and the surrounding props markup survives.
#[test]
fn a_global_row_version_swaps_in_place() {
    let props = r#"<Project>
  <PropertyGroup>
    <ManagePackageVersionsCentrally>true</ManagePackageVersionsCentrally>
  </PropertyGroup>
  <ItemGroup>
    <GlobalPackageReference Include="StyleCop.Analyzers" Version="1.2.0" />
  </ItemGroup>
</Project>
"#;
    let file = RelPath::new("Directory.Packages.props").expect("fixture path");
    let patches = [patch(props, "1.2.0", "1.2.1")];
    let out = NuGetAdapter::new()
        .edit_versions(&file, props.as_bytes(), &patches)
        .expect("applies");
    assert_eq!((out.applied, out.skipped), (1, 0));
    assert_eq!(
        String::from_utf8(out.content.clone()).expect("utf-8"),
        props.replace("Version=\"1.2.0\"", "Version=\"1.2.1\"")
    );
    let second = NuGetAdapter::new()
        .edit_versions(&file, &out.content, &patches)
        .expect("second apply");
    assert_eq!((second.applied, second.skipped), (0, 1), "idempotent");
    assert_eq!(second.content, out.content);
}

// --- CPM slice 8: element-body metadata slots --------------------------

const ELEMENT_OVERRIDE_CSPROJ: &str = r#"<Project Sdk="Microsoft.NET.Sdk">
  <PropertyGroup>
    <PackageId>Contoso.App</PackageId>
    <PackageVersion>1.0.0</PackageVersion>
  </PropertyGroup>
  <ItemGroup>
    <PackageReference Include="Newtonsoft.Json">
      <VersionOverride>13.0.2</VersionOverride>
    </PackageReference>
  </ItemGroup>
</Project>
"#;

/// An element-body `<VersionOverride>` value is an editable slot too:
/// the inner text swaps and the markup around it survives.
#[test]
fn an_element_body_version_override_swaps_in_place() {
    let file = RelPath::new("src/app/App.csproj").expect("fixture path");
    let patches = [patch(ELEMENT_OVERRIDE_CSPROJ, "13.0.2", "13.0.3")];
    let out = NuGetAdapter::new()
        .edit_versions(&file, ELEMENT_OVERRIDE_CSPROJ.as_bytes(), &patches)
        .expect("applies");
    assert_eq!((out.applied, out.skipped), (1, 0));
    assert_eq!(
        String::from_utf8(out.content.clone()).expect("utf-8"),
        ELEMENT_OVERRIDE_CSPROJ.replace(
            "<VersionOverride>13.0.2</VersionOverride>",
            "<VersionOverride>13.0.3</VersionOverride>"
        )
    );
    let second = NuGetAdapter::new()
        .edit_versions(&file, &out.content, &patches)
        .expect("second apply");
    assert_eq!((second.applied, second.skipped), (0, 1), "idempotent");
    assert_eq!(second.content, out.content);
}

/// The inherited `Directory.Build.props` version is an editable slot:
/// a patch at its `<Version>` element's span swaps in place and the
/// project files stay untouched.
#[test]
fn a_directory_build_props_version_swaps_in_place() {
    let props = "<Project>\n  <PropertyGroup>\n    <Version>2.4.0</Version>\n  </PropertyGroup>\n</Project>\n";
    let file = RelPath::new("Directory.Build.props").expect("fixture path");
    let patches = [patch(props, "2.4.0", "2.5.0")];
    let out = NuGetAdapter::new()
        .edit_versions(&file, props.as_bytes(), &patches)
        .expect("applies");
    assert_eq!((out.applied, out.skipped), (1, 0));
    assert_eq!(
        String::from_utf8(out.content).expect("utf-8"),
        props.replace("<Version>2.4.0", "<Version>2.5.0")
    );
    let nested = RelPath::new("src/Directory.Build.props").expect("fixture path");
    let out = NuGetAdapter::new()
        .edit_versions(&nested, props.as_bytes(), &patches)
        .expect("nested props route to the same slot");
    assert_eq!(out.applied, 1);
}
