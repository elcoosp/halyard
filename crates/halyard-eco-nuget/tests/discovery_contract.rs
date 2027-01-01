//! The M8 `NuGet` cell's discovery contract (`docs/HALYARD_ARCHITECTURE.md`
//! §17 YEAR 2, M8 row — *"More ecosystems"*, the `NuGet` cell — the next
//! listed cell after the shipped `Maven/Gradle` half (ADR-0058), gate
//! *"each: discover/edit/publish/resume tests + replay on 2 real
//! repos"*; VERIFIED grammar in `docs/research/nuget-grammars.md`).
//!
//! This is the plan's acceptance criterion pinned as code: SDK-style
//! `.csproj` projects discover as nuget rows — the package identity
//! follows the documented chain (`PackageId` → `$(AssemblyName)` → the
//! manifest file stem), the pack version resolves `PackageVersion` →
//! `Version` (*"Default is the value of `$(Version)`"*), a
//! `<ProjectReference Include="..\Lib\Lib.csproj"/>` is the
//! proven-internal edge (*"Project to project references are considered
//! by default as `NuGet` package references"*), and every `NuGet`-legal
//! spelling the plan contract's semver cannot render (`1.0.0.0`, a
//! `VersionPrefix`/`VersionSuffix` composite) is warned, unpublishable,
//! never rewritten.

use halyard_core::EcosystemAdapter;
use halyard_core::discover::{DiscoverCtx, DiscoverError, RawVersionSource};
use halyard_core::package::{Ecosystem, ReqSpec};
use halyard_eco_nuget::NuGetAdapter;

/// Builds a context from `(path, body)` fixture files.
fn ctx_with(files: &[(&str, &str)]) -> DiscoverCtx {
    let mut ctx = DiscoverCtx::new();
    for (path, body) in files {
        assert!(ctx.insert_file(path, body.as_bytes().to_vec()), "{path}");
    }
    ctx
}

const APP_CSPROJ: &str = r#"<?xml version="1.0" encoding="utf-8"?>
<!-- the pack-consuming application project -->
<Project Sdk="Microsoft.NET.Sdk">
  <PropertyGroup>
    <TargetFramework>net10.0</TargetFramework>
    <PackageId>Contoso.App</PackageId>
    <PackageVersion>1.2.3</PackageVersion>
  </PropertyGroup>
  <ItemGroup>
    <ProjectReference Include="..\lib\Lib.csproj" />
    <PackageReference Include="Newtonsoft.Json" Version="13.0.3" />
  </ItemGroup>
</Project>
"#;

const LIB_CSPROJ: &str = r#"<Project Sdk="Microsoft.NET.Sdk">
  <PropertyGroup>
    <TargetFramework>net10.0</TargetFramework>
    <Version>2.0.0</Version>
  </PropertyGroup>
</Project>
"#;

/// The SDK-style workspace discovers: every `.csproj` with the `Sdk`
/// attribute is a row, the identity rides `PackageId` (or the documented
/// `$(AssemblyName)` / file-stem defaults), the pack version resolves
/// `PackageVersion` → `Version`, and the `ProjectReference` naming a
/// member manifest is the proven-internal edge while the
/// `PackageReference` stays registry-resolved (external).
/// The empty-row assertion (the pedantic `assert_is_empty` shape).
fn assert_empty<T>(rows: &[T]) {
    assert!(rows.is_empty(), "expected no rows");
}

#[test]
fn the_sdk_style_workspace_discovers_rows_with_the_proven_edge() {
    let ctx = ctx_with(&[
        ("src/app/App.csproj", APP_CSPROJ),
        ("src/lib/Lib.csproj", LIB_CSPROJ),
    ]);
    let rows = NuGetAdapter::new().discover(&ctx).expect("discovery");
    assert_eq!(rows.len(), 2, "both SDK-style projects are rows");
    let app = rows.first().expect("the app row");
    let lib = rows.get(1).expect("the lib row");
    assert_eq!(app.name, "Contoso.App", "the PackageId is the identity");
    assert_eq!(app.ecosystem, Ecosystem::Nuget);
    assert_eq!(app.manifest, "src/app/App.csproj");
    assert_eq!(
        app.version
            .as_ref()
            .map(std::string::ToString::to_string)
            .as_deref(),
        Some("1.2.3"),
        "PackageVersion is the pack version"
    );
    assert_eq!(app.version_source, RawVersionSource::Local);
    assert!(
        app.publishable,
        "the dotnet argv arm landed (ADR-0059 continued) — the documented \
         packability gate governs, not the disabled posture"
    );
    assert_eq!(
        lib.name, "Lib",
        "the identity falls to the manifest file stem"
    );
    assert_eq!(
        lib.version
            .as_ref()
            .map(std::string::ToString::to_string)
            .as_deref(),
        Some("2.0.0"),
        "Version is the PackageVersion fallback"
    );
    // The proven-internal edge: the ProjectReference names the member's
    // manifest; the dep row resolves to the member's identity name.
    let proj_ref = app
        .deps
        .iter()
        .find(|dep| dep.internal)
        .expect("the project reference is internal");
    assert_eq!(proj_ref.name, "Lib", "the edge names the member identity");
    // The external package reference: registry-resolved, verbatim range.
    let pkg_ref = app
        .deps
        .iter()
        .find(|dep| !dep.internal)
        .expect("the package reference is external");
    assert_eq!(pkg_ref.name, "Newtonsoft.Json");
    assert!(
        !pkg_ref.raw.is_empty(),
        "the range text rides verbatim (ReqSpec::Other)"
    );
}

/// The edit site is the element pack consumes: `PackageVersion` when
/// present, else `Version` — the spans land on the value bytes.
#[test]
fn the_edit_site_is_the_packageversion_or_version_element() {
    let ctx = ctx_with(&[
        ("src/app/App.csproj", APP_CSPROJ),
        ("src/lib/Lib.csproj", LIB_CSPROJ),
    ]);
    let rows = NuGetAdapter::new().discover(&ctx).expect("discovery");
    let app = rows.first().expect("the app row");
    let site = app.version_site.as_ref().expect("the app row has a site");
    assert_eq!(site.file.as_str(), "src/app/App.csproj");
    let text = APP_CSPROJ.as_bytes();
    let expected = text
        .windows(5)
        .position(|w| w == b"1.2.3")
        .expect("fixture offset");
    let span = site.spans.first().expect("the span");
    assert_eq!(
        span.start,
        u32::try_from(expected).expect("fits"),
        "PackageVersion span"
    );
    assert_eq!(
        span.end,
        u32::try_from(expected + 5).expect("fits"),
        "PackageVersion span end"
    );
    let lib = rows.get(1).expect("the lib row");
    let lib_site = lib.version_site.as_ref().expect("the lib row has a site");
    let lib_text = LIB_CSPROJ.as_bytes();
    let lib_expected = lib_text
        .windows(5)
        .position(|w| w == b"2.0.0")
        .expect("fixture offset");
    let lib_span = lib_site.spans.first().expect("the span");
    assert_eq!(
        lib_span.start,
        u32::try_from(lib_expected).expect("fits"),
        "the Version span"
    );
}

/// A project whose root `Project` element carries neither the `Sdk`
/// attribute nor the `Sdk` child element is a classic (non-SDK) project:
/// its metadata may live outside the file — consumed unmodeled with a
/// warning, never guessed.
#[test]
fn a_classic_project_without_an_sdk_is_consumed_unmodeled() {
    let ctx = ctx_with(&[(
        "legacy/Legacy.csproj",
        r#"<Project ToolsVersion="15.0" xmlns="http://schemas.microsoft.com/developer/msbuild/2003">
  <PropertyGroup>
    <Version>1.0.0</Version>
  </PropertyGroup>
</Project>
"#,
    )]);
    let rows = NuGetAdapter::new().discover(&ctx).expect("discovery");
    assert!(rows.is_empty(), "the classic project plans no row");
}

/// The top-level `<Sdk Name="..."/>` child element declares the SDK too
/// (the documented second form) — the project is SDK-style.
#[test]
fn the_sdk_child_element_declares_the_sdk() {
    let ctx = ctx_with(&[(
        "sdkchild/SdkChild.csproj",
        r#"<Project>
  <Sdk Name="Microsoft.NET.Sdk" />
  <PropertyGroup>
    <Version>0.3.0</Version>
  </PropertyGroup>
</Project>
"#,
    )]);
    let rows = NuGetAdapter::new().discover(&ctx).expect("discovery");
    assert_eq!(rows.len(), 1, "the SDK-child form is SDK-style");
    assert_eq!(rows.first().expect("the row").name, "SdkChild");
    assert_eq!(
        rows.first()
            .expect("the row")
            .version
            .as_ref()
            .map(std::string::ToString::to_string)
            .as_deref(),
        Some("0.3.0")
    );
}

/// `NuGet`-legal spellings the plan contract's semver cannot render —
/// four-part `1.0.0.0`, two-part `1.0` — are warned, unpublishable, no
/// edit site, never rewritten (the ADR-0056 discipline; `package-versioning`
/// documents them as *"accepted and equal"* to their canonical forms).
#[test]
fn a_non_semver_nuget_spelling_is_warned_and_never_rewritten() {
    let ctx = ctx_with(&[(
        "four/Four.csproj",
        r#"<Project Sdk="Microsoft.NET.Sdk">
  <PropertyGroup>
    <Version>1.0.0.0</Version>
  </PropertyGroup>
</Project>
"#,
    )]);
    let rows = NuGetAdapter::new().discover(&ctx).expect("discovery");
    assert_eq!(rows.len(), 1);
    let row = rows.first().expect("the row");
    assert!(row.version.is_none(), "the four-part form plans no version");
    assert!(row.version_site.is_none(), "no site — never rewritten");
    assert!(
        row.warnings
            .iter()
            .any(|w| w.code == "non-canonical-version"),
        "the spelling is warned: {:?}",
        row.warnings
    );
}

/// The `VersionPrefix`/`VersionSuffix` composite is evaluation
/// semantics a pure discovery pass does not compute (*"Setting
/// `PackageVersion` overwrites `VersionPrefix`"*) — warned, no site.
#[test]
fn the_prefix_suffix_composite_is_warned_unplannable() {
    let ctx = ctx_with(&[(
        "pre/Pre.csproj",
        r#"<Project Sdk="Microsoft.NET.Sdk">
  <PropertyGroup>
    <VersionPrefix>1.2.0</VersionPrefix>
    <VersionSuffix>rc</VersionSuffix>
  </PropertyGroup>
</Project>
"#,
    )]);
    let rows = NuGetAdapter::new().discover(&ctx).expect("discovery");
    assert_eq!(rows.len(), 1);
    let row = rows.first().expect("the row");
    assert!(row.version.is_none(), "the composite plans no version");
    assert!(
        row.warnings
            .iter()
            .any(|w| w.code == "non-canonical-version"),
        "the composite is warned: {:?}",
        row.warnings
    );
}

/// A project with no version property at all is warned `no-version` and
/// plans no row version (the go/maven no-version posture — inherited
/// values from `Directory.Build.props` are evaluation semantics, §7 of
/// the research note).
#[test]
fn a_project_without_a_version_property_is_warned() {
    let ctx = ctx_with(&[(
        "plain/Plain.csproj",
        r#"<Project Sdk="Microsoft.NET.Sdk">
  <PropertyGroup>
    <TargetFramework>net10.0</TargetFramework>
  </PropertyGroup>
</Project>
"#,
    )]);
    let rows = NuGetAdapter::new().discover(&ctx).expect("discovery");
    assert_eq!(rows.len(), 1);
    let row = rows.first().expect("the row");
    assert!(row.version.is_none());
    assert!(row.version_site.is_none());
    assert!(
        row.warnings.iter().any(|w| w.code == "no-version"),
        "the missing version is warned: {:?}",
        row.warnings
    );
}

/// A conditioned `PropertyGroup` or version element is build evaluation
/// semantics (documented conditions on `ItemGroup`/properties) — the
/// value may not be the pack-time one: consumed unmodeled with a
/// warning, never planned.
#[test]
fn a_conditioned_version_is_consumed_unmodeled() {
    let ctx = ctx_with(&[(
        "cond/Cond.csproj",
        r#"<Project Sdk="Microsoft.NET.Sdk">
  <PropertyGroup Condition="'$(Configuration)' == 'Release'">
    <Version>9.9.9</Version>
  </PropertyGroup>
  <PropertyGroup>
    <TargetFramework>net10.0</TargetFramework>
  </PropertyGroup>
</Project>
"#,
    )]);
    let rows = NuGetAdapter::new().discover(&ctx).expect("discovery");
    assert_eq!(rows.len(), 1);
    let row = rows.first().expect("the row");
    assert!(
        row.version.is_none(),
        "a conditioned version never plans (the value may not be pack-time)"
    );
    assert!(
        row.warnings.iter().any(|w| w.code == "ignored-section"),
        "the conditioned block is warned: {:?}",
        row.warnings
    );
}

/// `Directory.Build.props` in the tree: the shared-import warning rides
/// every row (the imported defaults are evaluation semantics), while the
/// project file's own version still plans (documented override rule).
#[test]
fn directory_build_props_warns_but_own_versions_still_plan() {
    let ctx = ctx_with(&[
        ("Directory.Build.props", "<Project />\n"),
        ("src/lib/Lib.csproj", LIB_CSPROJ),
    ]);
    let rows = NuGetAdapter::new().discover(&ctx).expect("discovery");
    assert_eq!(rows.len(), 1);
    let row = rows.first().expect("the row");
    assert_eq!(
        row.version
            .as_ref()
            .map(std::string::ToString::to_string)
            .as_deref(),
        Some("2.0.0"),
        "the project file's own Version overrides the imported defaults"
    );
    assert!(
        row.warnings
            .iter()
            .any(|w| w.code == "ignored-section" && w.message.contains("Directory.Build.props")),
        "the shared import is warned: {:?}",
        row.warnings
    );
}

/// A `ProjectReference` naming a file the committed tree does not
/// contain is a fail-closed glob error (the Maven `<module>` posture —
/// a proven edge must prove itself against the tree).
#[test]
fn a_projectreference_outside_the_tree_refuses() {
    let ctx = ctx_with(&[(
        "dangling/Dangling.csproj",
        r#"<Project Sdk="Microsoft.NET.Sdk">
  <PropertyGroup>
    <Version>1.0.0</Version>
  </PropertyGroup>
  <ItemGroup>
    <ProjectReference Include="..\missing\Missing.csproj" />
  </ItemGroup>
</Project>
"#,
    )]);
    let err = NuGetAdapter::new()
        .discover(&ctx)
        .expect_err("the dangling reference refuses");
    assert!(
        matches!(err, DiscoverError::Glob { .. }),
        "fail closed: {err}"
    );
}

/// The identity chain's middle step: `AssemblyName` (the documented
/// `$(PackageId)` default source) is used when `PackageId` is absent.
#[test]
fn the_assembly_name_is_the_identity_fallback() {
    let ctx = ctx_with(&[(
        "asm/Any.csproj",
        r#"<Project Sdk="Microsoft.NET.Sdk">
  <PropertyGroup>
    <AssemblyName>Contoso.Assembly</AssemblyName>
    <Version>1.0.0</Version>
  </PropertyGroup>
</Project>
"#,
    )]);
    let rows = NuGetAdapter::new().discover(&ctx).expect("discovery");
    assert_eq!(rows.len(), 1);
    assert_eq!(rows.first().expect("the row").name, "Contoso.Assembly");
}

/// `<IsPackable>false</IsPackable>`: the project cannot pack (the
/// documented default is `true`) — the row keeps its version (a release
/// tag still plans) and warns.
#[test]
fn an_unpackable_project_keeps_its_version_and_warns() {
    let ctx = ctx_with(&[(
        "nopack/NoPack.csproj",
        r#"<Project Sdk="Microsoft.NET.Sdk">
  <PropertyGroup>
    <IsPackable>false</IsPackable>
    <Version>1.0.0</Version>
  </PropertyGroup>
</Project>
"#,
    )]);
    let rows = NuGetAdapter::new().discover(&ctx).expect("discovery");
    assert_eq!(rows.len(), 1);
    let row = rows.first().expect("the row");
    assert_eq!(
        row.version
            .as_ref()
            .map(std::string::ToString::to_string)
            .as_deref(),
        Some("1.0.0"),
        "the version still plans"
    );
    assert!(
        row.warnings.iter().any(|w| w.code == "not-packable"),
        "the unpackable declaration is warned: {:?}",
        row.warnings
    );
}

/// A later re-declaration overwrites the earlier one (the documented
/// override rule): the row's version and edit site follow the winning
/// element.
#[test]
fn a_redeclared_version_follows_the_last_declaration() {
    let ctx = ctx_with(&[("twice/Twice.csproj", TWICE_CSPROJ)]);
    let rows = NuGetAdapter::new().discover(&ctx).expect("discovery");
    assert_eq!(rows.len(), 1);
    let row = rows.first().expect("the row");
    assert_eq!(
        row.version
            .as_ref()
            .map(std::string::ToString::to_string)
            .as_deref(),
        Some("1.4.0"),
        "the later declaration wins"
    );
    let site = row.version_site.as_ref().expect("the winner has a site");
    let expected = TWICE_CSPROJ
        .as_bytes()
        .windows(5)
        .position(|w| w == b"1.4.0")
        .expect("offset");
    assert_eq!(
        site.spans.first().expect("the span").start,
        u32::try_from(expected).expect("fits")
    );
}

/// No `.csproj` at all: an empty result (the orchestrator merges
/// adapters, so an empty result is correct — the go/pypi/maven posture).
#[test]
fn a_repo_without_csproj_files_discovers_nothing() {
    let ctx = DiscoverCtx::new();
    let rows = NuGetAdapter::new().discover(&ctx).expect("discovery");
    assert_empty(&rows);
}

/// The twice fixture (kept beside the test that pins its offset).
const TWICE_CSPROJ: &str = r#"<Project Sdk="Microsoft.NET.Sdk">
  <PropertyGroup>
    <Version>1.0.0</Version>
  </PropertyGroup>
  <PropertyGroup>
    <Version>1.4.0</Version>
  </PropertyGroup>
</Project>
"#;

/// The adapter consumes only `.csproj` files from the context: other
/// manifests (a stray `pom.xml`) never produce nuget rows.
#[test]
fn only_csproj_files_are_nuget_manifests() {
    let ctx = ctx_with(&[("pom.xml", "<project/>")]);
    let rows = NuGetAdapter::new().discover(&ctx).expect("discovery");
    assert_empty(&rows);
}

// The §17 M8 `NuGet` cell's publish half (ADR-0059): rows carry
// `publishable = true` the day the `dotnet` argv arm lands — the
// documented packability posture (`docs/research/nuget-grammars.md`
// §10) is the gate: *"IsPackable — A Boolean value that specifies
// whether the project can be packed. The default value is `true`"*;
// `<IsPackable>false</IsPackable>` keeps the row unpublishable.
#[test]
fn canonical_rows_publish_and_unpackable_rows_do_not() -> Result<(), Box<dyn std::error::Error>> {
    // A ref-free canonical row (a `ProjectReference` outside the ctx
    // refuses at the glob gate — the proven-edge contract).
    const CANONICAL: &str = r#"<Project Sdk="Microsoft.NET.Sdk">
  <PropertyGroup>
    <TargetFramework>net10.0</TargetFramework>
    <PackageId>Contoso.App</PackageId>
    <PackageVersion>1.2.3</PackageVersion>
  </PropertyGroup>
</Project>
"#;
    let rows = NuGetAdapter::new()
        .discover(&ctx_with(&[("App.csproj", CANONICAL)]))
        .expect("discovery");
    let row = rows.first().ok_or("the canonical row exists")?;
    assert!(
        row.publishable,
        "a canonical SDK-style row is publishable (the argv arm landed)"
    );

    let unpackable = r#"<Project Sdk="Microsoft.NET.Sdk">
  <PropertyGroup>
    <Version>1.0.0</Version>
    <IsPackable>false</IsPackable>
  </PropertyGroup>
</Project>
"#;
    let rows = NuGetAdapter::new()
        .discover(&ctx_with(&[("App.csproj", unpackable)]))
        .expect("discovery");
    let row = rows.first().ok_or("the unpackable row exists")?;
    assert!(
        !row.publishable,
        "IsPackable=false keeps the row unpublishable"
    );
    assert!(
        row.warnings.iter().any(|w| w.code == "not-packable"),
        "the packability refusal is a recorded warning: {:?}",
        row.warnings
    );
    Ok(())
}

// --- CPM slice 2: `Directory.Packages.props` resolution -----------------

const CENTRAL_PROPS: &str = r#"<Project>
  <PropertyGroup>
    <ManagePackageVersionsCentrally>true</ManagePackageVersionsCentrally>
  </PropertyGroup>
  <ItemGroup>
    <PackageVersion Include="Newtonsoft.Json" Version="13.0.3" />
    <PackageVersion Include="Serilog" Version="3.1.1" />
  </ItemGroup>
</Project>
"#;

const CENTRAL_APP_CSPROJ: &str = r#"<Project Sdk="Microsoft.NET.Sdk">
  <PropertyGroup>
    <TargetFramework>net10.0</TargetFramework>
    <PackageId>Contoso.App</PackageId>
    <PackageVersion>1.2.3</PackageVersion>
  </PropertyGroup>
  <ItemGroup>
    <PackageReference Include="Newtonsoft.Json" />
    <PackageReference Include="Serilog" Version="3.1.1" />
  </ItemGroup>
</Project>
"#;

/// A `<PackageReference>` with no `Version` under
/// `ManagePackageVersionsCentrally` takes its version from the
/// `Directory.Packages.props` row, and the edit site is that row's
/// version text — the project file is not an edit target.
#[test]
fn a_versionless_reference_takes_the_central_row_version_and_site() {
    let ctx = ctx_with(&[
        ("Directory.Packages.props", CENTRAL_PROPS),
        ("src/app/App.csproj", CENTRAL_APP_CSPROJ),
    ]);
    let rows = NuGetAdapter::new().discover(&ctx).expect("discovery");
    let app = rows.first().expect("the app row");
    let dep = app
        .deps
        .iter()
        .find(|dep| dep.name == "Newtonsoft.Json")
        .expect("the versionless reference resolves");
    assert_eq!(
        dep.req,
        ReqSpec::Other {
            raw: "13.0.3".to_owned().into()
        },
        "the central row's version is the requirement"
    );
    assert_eq!(
        dep.site.file.to_string(),
        "Directory.Packages.props",
        "the edit site is the props file, not the csproj"
    );
    let span = dep
        .site
        .spans
        .first()
        .expect("the central row's version span");
    let start = usize::try_from(span.start).unwrap_or_default();
    let end = usize::try_from(span.end).unwrap_or_default();
    assert_eq!(
        CENTRAL_PROPS.get(start..end),
        Some("13.0.3"),
        "the span lands on the trimmed version text in the props file"
    );
    assert!(
        !CENTRAL_APP_CSPROJ.contains("13.0.3"),
        "the csproj never carries the central version text — the props file is the only edit target"
    );
}

/// A reference carrying its own `Version` keeps its own csproj site
/// even under central management (CPM only fills the version-less rows).
#[test]
fn an_explicit_reference_keeps_its_csproj_site_under_cpm() {
    let ctx = ctx_with(&[
        ("Directory.Packages.props", CENTRAL_PROPS),
        ("src/app/App.csproj", CENTRAL_APP_CSPROJ),
    ]);
    let rows = NuGetAdapter::new().discover(&ctx).expect("discovery");
    let app = rows.first().expect("the app row");
    let dep = app
        .deps
        .iter()
        .find(|dep| dep.name == "Serilog")
        .expect("the explicit reference");
    assert_eq!(dep.site.file.to_string(), "src/app/App.csproj");
    let span = dep.site.spans.first().expect("the csproj version span");
    let start = usize::try_from(span.start).unwrap_or_default();
    let end = usize::try_from(span.end).unwrap_or_default();
    assert_eq!(CENTRAL_APP_CSPROJ.get(start..end), Some("3.1.1"));
}

/// The switch off — or no props file at all — keeps today's behaviour:
/// a version-less row emits the empty requirement and no site spans.
#[test]
fn central_management_off_or_absent_keeps_the_versionless_row_unresolved() {
    const OFF: &str = r#"<Project>
  <PropertyGroup>
    <ManagePackageVersionsCentrally>false</ManagePackageVersionsCentrally>
  </PropertyGroup>
  <ItemGroup>
    <PackageVersion Include="Newtonsoft.Json" Version="13.0.3" />
  </ItemGroup>
</Project>
"#;
    for files in [
        vec![
            ("Directory.Packages.props", OFF),
            ("App.csproj", CENTRAL_APP_CSPROJ),
        ],
        vec![("App.csproj", CENTRAL_APP_CSPROJ)],
    ] {
        let ctx = ctx_with(&files);
        let rows = NuGetAdapter::new().discover(&ctx).expect("discovery");
        let app = rows.first().expect("the app row");
        let dep = app
            .deps
            .iter()
            .find(|dep| dep.name == "Newtonsoft.Json")
            .expect("the versionless reference");
        assert!(dep.raw.is_empty(), "no version is borrowed");
        assert_eq!(dep.site.file.to_string(), "App.csproj");
        assert!(dep.site.spans.is_empty(), "no edit site");
    }
}

/// The nearest `Directory.Packages.props` walking up from the project
/// directory scopes the resolution (a nested props file wins over the
/// repository root's).
#[test]
fn the_nearest_directory_packages_props_scopes_the_resolution() {
    let root_props = CENTRAL_PROPS.replace("13.0.3", "12.0.1");
    let nested_props = CENTRAL_PROPS.replace("13.0.3", "14.0.0");
    let lib = LIB_CSPROJ.replace("2.0.0", "2.1.0");
    let ctx = ctx_with(&[
        ("Directory.Packages.props", root_props.as_str()),
        ("src/app/Directory.Packages.props", nested_props.as_str()),
        ("src/app/App.csproj", CENTRAL_APP_CSPROJ),
        ("src/lib/Lib.csproj", lib.as_str()),
    ]);
    let rows = NuGetAdapter::new().discover(&ctx).expect("discovery");
    let app = rows.first().expect("the app row");
    let app_dep = app
        .deps
        .iter()
        .find(|dep| dep.name == "Newtonsoft.Json")
        .expect("the app's versionless reference");
    assert_eq!(
        app_dep.raw,
        halyard_core::BString::from("14.0.0"),
        "the nested props wins"
    );
    assert_eq!(
        app_dep.site.file.to_string(),
        "src/app/Directory.Packages.props"
    );
}

/// A conditioned central row is consumed unmodeled and never resolves a
/// reference behind the caller's back.
#[test]
fn a_conditioned_central_row_does_not_resolve() {
    let props = r#"<Project>
  <PropertyGroup>
    <ManagePackageVersionsCentrally>true</ManagePackageVersionsCentrally>
  </PropertyGroup>
  <ItemGroup>
    <PackageVersion Include="Newtonsoft.Json" Condition="'$(Ci)' == 'true'" Version="13.0.3" />
  </ItemGroup>
</Project>
"#;
    let ctx = ctx_with(&[
        ("Directory.Packages.props", props),
        ("App.csproj", CENTRAL_APP_CSPROJ),
    ]);
    let rows = NuGetAdapter::new().discover(&ctx).expect("discovery");
    let app = rows.first().expect("the app row");
    let dep = app
        .deps
        .iter()
        .find(|dep| dep.name == "Newtonsoft.Json")
        .expect("the versionless reference");
    assert!(
        dep.raw.is_empty(),
        "no version is borrowed from a conditioned row"
    );
    assert!(dep.site.spans.is_empty(), "no edit site");
}

/// A commented central row is not live: the live row wins, and a file
/// whose only row is commented resolves nothing.
#[test]
fn a_commented_central_row_never_resolves() {
    let props = r#"<Project>
  <PropertyGroup>
    <ManagePackageVersionsCentrally>true</ManagePackageVersionsCentrally>
  </PropertyGroup>
  <ItemGroup>
    <PackageVersion Include="Serilog" Version="3.1.1" />
    <!-- <PackageVersion Include="Serilog" Version="2.0.0" /> -->
  </ItemGroup>
</Project>
"#;
    let serilog_ref = r#"<Project Sdk="Microsoft.NET.Sdk">
  <PropertyGroup><PackageId>Contoso.App</PackageId><PackageVersion>1.2.3</PackageVersion></PropertyGroup>
  <ItemGroup><PackageReference Include="Serilog" /></ItemGroup>
</Project>
"#;
    let ctx = ctx_with(&[
        ("Directory.Packages.props", props),
        ("App.csproj", serilog_ref),
    ]);
    let rows = NuGetAdapter::new().discover(&ctx).expect("discovery");
    let app = rows.first().expect("the app row");
    let dep = app
        .deps
        .iter()
        .find(|dep| dep.name == "Serilog")
        .expect("the reference");
    assert_eq!(
        dep.req,
        ReqSpec::Other {
            raw: "3.1.1".to_owned().into()
        },
        "the commented row never wins"
    );

    let only_commented = r#"<Project>
  <PropertyGroup>
    <ManagePackageVersionsCentrally>true</ManagePackageVersionsCentrally>
  </PropertyGroup>
  <ItemGroup>
    <!-- <PackageVersion Include="Newtonsoft.Json" Version="13.0.3" /> -->
  </ItemGroup>
</Project>
"#;
    let ctx = ctx_with(&[
        ("Directory.Packages.props", only_commented),
        ("App.csproj", CENTRAL_APP_CSPROJ),
    ]);
    let rows = NuGetAdapter::new().discover(&ctx).expect("discovery");
    let app = rows.first().expect("the app row");
    let dep = app
        .deps
        .iter()
        .find(|dep| dep.name == "Newtonsoft.Json")
        .expect("the versionless reference");
    assert!(dep.raw.is_empty(), "a commented row resolves nothing");
    assert!(dep.site.spans.is_empty(), "no edit site");
}

/// A row inside a conditioned `<ItemGroup>` inherits the condition and
/// never resolves a reference.
#[test]
fn a_group_conditioned_central_row_never_resolves() {
    let props = r#"<Project>
  <PropertyGroup>
    <ManagePackageVersionsCentrally>true</ManagePackageVersionsCentrally>
  </PropertyGroup>
  <ItemGroup>
    <PackageVersion Include="Newtonsoft.Json" Version="13.0.3" />
  </ItemGroup>
  <ItemGroup Condition="'$(TargetFramework)' == 'net8.0'">
    <PackageVersion Include="Newtonsoft.Json" Version="12.0.1" />
  </ItemGroup>
</Project>
"#;
    let ctx = ctx_with(&[
        ("Directory.Packages.props", props),
        ("App.csproj", CENTRAL_APP_CSPROJ),
    ]);
    let rows = NuGetAdapter::new().discover(&ctx).expect("discovery");
    let app = rows.first().expect("the app row");
    let dep = app
        .deps
        .iter()
        .find(|dep| dep.name == "Newtonsoft.Json")
        .expect("the versionless reference");
    assert_eq!(
        dep.req,
        ReqSpec::Other {
            raw: "13.0.3".to_owned().into()
        },
        "the unconditioned row governs; the conditioned group's row is unmodeled"
    );
}

/// `NuGet` package identities are case-insensitive: a reference spelled
/// in another case still takes the central row.
#[test]
fn the_central_lookup_ignores_case() {
    let csproj = CENTRAL_APP_CSPROJ.replace("Newtonsoft.Json", "newtonsoft.json");
    let ctx = ctx_with(&[
        ("Directory.Packages.props", CENTRAL_PROPS),
        ("App.csproj", csproj.as_str()),
    ]);
    let rows = NuGetAdapter::new().discover(&ctx).expect("discovery");
    let app = rows.first().expect("the app row");
    let dep = app
        .deps
        .iter()
        .find(|dep| dep.name == "newtonsoft.json")
        .expect("the versionless reference");
    assert_eq!(
        dep.req,
        ReqSpec::Other {
            raw: "13.0.3".to_owned().into()
        },
        "the central lookup ignores case"
    );
}

/// A `<PackageReference>` whose `Include` names a discovered member's
/// package identity (case-insensitive) is the internal edge onto that
/// member, carrying the central row's version and site; a reference to
/// any other package stays registry-resolved (external).
#[test]
fn a_package_reference_naming_a_member_is_the_internal_edge() {
    const LIB: &str = r#"<Project Sdk="Microsoft.NET.Sdk">
  <PropertyGroup>
    <PackageId>Contoso.Lib</PackageId>
    <PackageVersion>1.2.3</PackageVersion>
  </PropertyGroup>
</Project>
"#;
    const APP: &str = r#"<Project Sdk="Microsoft.NET.Sdk">
  <PropertyGroup>
    <PackageId>Contoso.App</PackageId>
    <PackageVersion>1.0.0</PackageVersion>
  </PropertyGroup>
  <ItemGroup>
    <PackageReference Include="contoso.lib" />
    <PackageReference Include="Newtonsoft.Json" />
  </ItemGroup>
</Project>
"#;
    const PROPS: &str = r#"<Project>
  <PropertyGroup>
    <ManagePackageVersionsCentrally>true</ManagePackageVersionsCentrally>
  </PropertyGroup>
  <ItemGroup>
    <PackageVersion Include="Contoso.Lib" Version="1.2.3" />
    <PackageVersion Include="Newtonsoft.Json" Version="13.0.3" />
  </ItemGroup>
</Project>
"#;
    let ctx = ctx_with(&[
        ("Directory.Packages.props", PROPS),
        ("src/lib/Lib.csproj", LIB),
        ("src/app/App.csproj", APP),
    ]);
    let rows = NuGetAdapter::new().discover(&ctx).expect("discovery");
    let app = rows
        .iter()
        .find(|row| row.name == "Contoso.App")
        .expect("the app row");
    let member = app
        .deps
        .iter()
        .find(|dep| dep.name == "Contoso.Lib")
        .expect("the member edge resolves to the member identity");
    assert!(member.internal, "a member identity is the internal edge");
    assert_eq!(
        member.req,
        ReqSpec::Other {
            raw: "1.2.3".to_owned().into()
        },
        "the central row supplies the version"
    );
    assert_eq!(member.site.file.to_string(), "Directory.Packages.props");
    let external = app
        .deps
        .iter()
        .find(|dep| dep.name == "Newtonsoft.Json")
        .expect("the registry reference");
    assert!(!external.internal, "a non-member reference stays external");
}

/// A `Directory.Packages.props` that is not UTF-8 (`MSBuild` also reads
/// UTF-16 props) is consumed unmodeled: it never fails discovery for the
/// whole repository, and no central row is borrowed from it.
#[test]
fn a_non_utf8_central_props_file_is_consumed_unmodeled() {
    let mut ctx = DiscoverCtx::new();
    assert!(ctx.insert_file(
        "Directory.Packages.props",
        vec![0xff, 0xfe, b'<', b'P', b'r', b'o', b'j']
    ));
    assert!(ctx.insert_file("App.csproj", CENTRAL_APP_CSPROJ.as_bytes().to_vec()));
    let rows = NuGetAdapter::new()
        .discover(&ctx)
        .expect("a non-UTF-8 props file never fails discovery");
    let app = rows.first().expect("the app row");
    let dep = app
        .deps
        .iter()
        .find(|dep| dep.name == "Newtonsoft.Json")
        .expect("the versionless reference");
    assert!(dep.raw.is_empty(), "no row is read from a non-UTF-8 file");
    assert!(dep.site.spans.is_empty(), "no edit site");
}

// --- CPM slice 7: VersionOverride rows and GlobalPackageReference -------

/// A `VersionOverride` attribute wins over the central row (the CPM
/// per-project escape hatch), and its csproj attribute is the edit site.
#[test]
fn a_version_override_wins_over_the_central_row() {
    let csproj = r#"<Project Sdk="Microsoft.NET.Sdk">
  <PropertyGroup>
    <PackageId>Contoso.App</PackageId>
    <PackageVersion>1.2.3</PackageVersion>
  </PropertyGroup>
  <ItemGroup>
    <PackageReference Include="Newtonsoft.Json" VersionOverride="13.0.1" />
  </ItemGroup>
</Project>
"#;
    let ctx = ctx_with(&[
        ("Directory.Packages.props", CENTRAL_PROPS),
        ("App.csproj", csproj),
    ]);
    let rows = NuGetAdapter::new().discover(&ctx).expect("discovery");
    let app = rows.first().expect("the app row");
    let dep = app
        .deps
        .iter()
        .find(|dep| dep.name == "Newtonsoft.Json")
        .expect("the overridden reference");
    assert_eq!(
        dep.req,
        ReqSpec::Other {
            raw: "13.0.1".to_owned().into()
        },
        "the override wins over the central 13.0.3 row"
    );
    assert_eq!(dep.site.file.to_string(), "App.csproj");
    let span = dep.site.spans.first().expect("the override span");
    let start = usize::try_from(span.start).unwrap_or_default();
    let end = usize::try_from(span.end).unwrap_or_default();
    assert_eq!(csproj.get(start..end), Some("13.0.1"));
}

/// A `<GlobalPackageReference>` row in the nearest props file applies to
/// every project in its scope, with the props row as its edit site.
#[test]
fn a_global_package_reference_applies_to_every_project_in_scope() {
    let props = r#"<Project>
  <PropertyGroup>
    <ManagePackageVersionsCentrally>true</ManagePackageVersionsCentrally>
  </PropertyGroup>
  <ItemGroup>
    <GlobalPackageReference Include="StyleCop.Analyzers" Version="1.2.0" />
  </ItemGroup>
</Project>
"#;
    let ctx = ctx_with(&[
        ("Directory.Packages.props", props),
        ("src/app/App.csproj", APP_CSPROJ),
        ("src/lib/Lib.csproj", LIB_CSPROJ),
    ]);
    let rows = NuGetAdapter::new().discover(&ctx).expect("discovery");
    assert_eq!(rows.len(), 2, "both projects are rows");
    for row in &rows {
        let dep = row
            .deps
            .iter()
            .find(|dep| dep.name == "StyleCop.Analyzers")
            .unwrap_or_else(|| panic!("{} gets the global reference", row.name));
        assert_eq!(
            dep.req,
            ReqSpec::Other {
                raw: "1.2.0".to_owned().into()
            },
            "{}",
            row.name
        );
        assert_eq!(dep.site.file.to_string(), "Directory.Packages.props");
        let span = dep.site.spans.first().expect("the global row span");
        let start = usize::try_from(span.start).unwrap_or_default();
        let end = usize::try_from(span.end).unwrap_or_default();
        assert_eq!(props.get(start..end), Some("1.2.0"));
        assert!(!dep.internal, "a non-member package stays external");
    }
}

// --- CPM slice 8: element-body metadata forms --------------------------

/// The `<VersionOverride>` metadata child form (`<PackageReference
/// Include="X"><VersionOverride>1.0</VersionOverride></PackageReference>`)
/// resolves like the attribute form and wins over the central row.
#[test]
fn an_element_body_version_override_wins_over_the_central_row() {
    let csproj = r#"<Project Sdk="Microsoft.NET.Sdk">
  <PropertyGroup>
    <PackageId>Contoso.App</PackageId>
    <PackageVersion>1.2.3</PackageVersion>
  </PropertyGroup>
  <ItemGroup>
    <PackageReference Include="Newtonsoft.Json">
      <VersionOverride>13.0.2</VersionOverride>
    </PackageReference>
  </ItemGroup>
</Project>
"#;
    let ctx = ctx_with(&[
        ("Directory.Packages.props", CENTRAL_PROPS),
        ("App.csproj", csproj),
    ]);
    let rows = NuGetAdapter::new().discover(&ctx).expect("discovery");
    let app = rows.first().expect("the app row");
    let dep = app
        .deps
        .iter()
        .find(|dep| dep.name == "Newtonsoft.Json")
        .expect("the overridden reference");
    assert_eq!(
        dep.req,
        ReqSpec::Other {
            raw: "13.0.2".to_owned().into()
        },
        "the element-body override wins over the central row"
    );
    assert_eq!(dep.site.file.to_string(), "App.csproj");
    let span = dep.site.spans.first().expect("the override span");
    let start = usize::try_from(span.start).unwrap_or_default();
    let end = usize::try_from(span.end).unwrap_or_default();
    assert_eq!(csproj.get(start..end), Some("13.0.2"));
}

/// The `<Version>` metadata child form resolves like the attribute form.
#[test]
fn an_element_body_version_resolves_like_the_attribute() {
    let csproj = r#"<Project Sdk="Microsoft.NET.Sdk">
  <PropertyGroup>
    <PackageId>Contoso.App</PackageId>
    <PackageVersion>1.2.3</PackageVersion>
  </PropertyGroup>
  <ItemGroup>
    <PackageReference Include="Newtonsoft.Json">
      <Version>13.0.7</Version>
    </PackageReference>
  </ItemGroup>
</Project>
"#;
    let ctx = ctx_with(&[("App.csproj", csproj)]);
    let rows = NuGetAdapter::new().discover(&ctx).expect("discovery");
    let app = rows.first().expect("the app row");
    let dep = app
        .deps
        .iter()
        .find(|dep| dep.name == "Newtonsoft.Json")
        .expect("the versioned reference");
    assert_eq!(
        dep.req,
        ReqSpec::Other {
            raw: "13.0.7".to_owned().into()
        },
        "the element-body version is the requirement"
    );
    let span = dep.site.spans.first().expect("the version span");
    let start = usize::try_from(span.start).unwrap_or_default();
    let end = usize::try_from(span.end).unwrap_or_default();
    assert_eq!(csproj.get(start..end), Some("13.0.7"));
}

// --- CPM slice 8 review: unmodeled element-body metadata shadows --------

/// A tainted or conditioned element-body `<Version>`/`<VersionOverride>`
/// leaves the row's version indeterminate: the attribute and the central
/// row are never used as a fallback.
#[test]
fn an_unmodeled_element_body_metadata_shadows_the_row_version() {
    let tainted_version = r#"<Project Sdk="Microsoft.NET.Sdk">
  <PropertyGroup>
    <PackageId>Contoso.App</PackageId>
    <PackageVersion>1.2.3</PackageVersion>
  </PropertyGroup>
  <ItemGroup>
    <PackageReference Include="Newtonsoft.Json" Version="13.0.7">
      <Version>13.0.9<!-- don't edit --></Version>
    </PackageReference>
  </ItemGroup>
</Project>
"#;
    let ctx = ctx_with(&[("App.csproj", tainted_version)]);
    let rows = NuGetAdapter::new().discover(&ctx).expect("discovery");
    let app = rows.first().expect("the app row");
    let dep = app
        .deps
        .iter()
        .find(|dep| dep.name == "Newtonsoft.Json")
        .expect("the reference row");
    assert!(
        dep.raw.is_empty(),
        "the shadowed attribute is never reported"
    );
    assert!(dep.site.spans.is_empty(), "no edit site");

    let tainted_override = r#"<Project Sdk="Microsoft.NET.Sdk">
  <PropertyGroup>
    <PackageId>Contoso.App</PackageId>
    <PackageVersion>1.2.3</PackageVersion>
  </PropertyGroup>
  <ItemGroup>
    <PackageReference Include="Newtonsoft.Json">
      <VersionOverride>13.0.9<!-- don't edit --></VersionOverride>
    </PackageReference>
  </ItemGroup>
</Project>
"#;
    let ctx = ctx_with(&[
        ("Directory.Packages.props", CENTRAL_PROPS),
        ("App.csproj", tainted_override),
    ]);
    let rows = NuGetAdapter::new().discover(&ctx).expect("discovery");
    let app = rows.first().expect("the app row");
    let dep = app
        .deps
        .iter()
        .find(|dep| dep.name == "Newtonsoft.Json")
        .expect("the reference row");
    assert!(
        dep.raw.is_empty(),
        "the central row is never the fallback for a shadowed override"
    );
    assert!(dep.site.spans.is_empty(), "no edit site");

    let conditioned_override = r#"<Project Sdk="Microsoft.NET.Sdk">
  <PropertyGroup>
    <PackageId>Contoso.App</PackageId>
    <PackageVersion>1.2.3</PackageVersion>
  </PropertyGroup>
  <ItemGroup>
    <PackageReference Include="Newtonsoft.Json" VersionOverride="1.1.1">
      <VersionOverride Condition="'$(Configuration)' == 'Release'">2.0.0</VersionOverride>
    </PackageReference>
  </ItemGroup>
</Project>
"#;
    let ctx = ctx_with(&[("App.csproj", conditioned_override)]);
    let rows = NuGetAdapter::new().discover(&ctx).expect("discovery");
    let app = rows.first().expect("the app row");
    let dep = app
        .deps
        .iter()
        .find(|dep| dep.name == "Newtonsoft.Json")
        .expect("the reference row");
    assert!(
        dep.raw.is_empty(),
        "a conditioned override shadows the attribute value"
    );
    assert!(dep.site.spans.is_empty(), "no edit site");
}

// --- SDK-style VB/F# project files -------------------------------------

/// SDK-style `.vbproj` and `.fsproj` projects are nuget manifests like
/// `.csproj`: the identity falls to the file stem and a `ProjectReference`
/// across project languages is the proven-internal edge.
#[test]
fn sdk_style_vbproj_and_fsproj_projects_are_nuget_manifests() {
    const LIB_VB: &str = r#"<Project Sdk="Microsoft.NET.Sdk">
  <PropertyGroup>
    <PackageVersion>2.0.0</PackageVersion>
  </PropertyGroup>
</Project>
"#;
    const APP_FS: &str = r#"<Project Sdk="Microsoft.NET.Sdk">
  <PropertyGroup>
    <PackageVersion>1.0.0</PackageVersion>
  </PropertyGroup>
  <ItemGroup>
    <ProjectReference Include="..\lib\Lib.vbproj" />
  </ItemGroup>
</Project>
"#;
    let ctx = ctx_with(&[
        ("src/lib/Lib.vbproj", LIB_VB),
        ("src/app/App.fsproj", APP_FS),
    ]);
    let rows = NuGetAdapter::new().discover(&ctx).expect("discovery");
    assert_eq!(rows.len(), 2, "both SDK-style projects are rows");
    let app = rows.first().expect("the app row");
    let lib = rows.get(1).expect("the lib row");
    assert_eq!(app.name, "App", "the .fsproj identity is the file stem");
    assert_eq!(app.manifest, "src/app/App.fsproj");
    assert_eq!(lib.name, "Lib", "the .vbproj identity is the file stem");
    assert_eq!(
        lib.version
            .as_ref()
            .map(std::string::ToString::to_string)
            .as_deref(),
        Some("2.0.0")
    );
    let edge = app
        .deps
        .iter()
        .find(|dep| dep.internal)
        .expect("the cross-language project reference is internal");
    assert_eq!(edge.name, "Lib", "the edge names the member identity");
}

/// A project file with an uppercase extension (`.VBproj`) is a manifest
/// like any other, and a reference to it resolves to the member.
#[test]
fn an_uppercase_project_extension_is_a_manifest() {
    const LIB_UPPER: &str = r#"<Project Sdk="Microsoft.NET.Sdk">
  <PropertyGroup>
    <PackageVersion>2.0.0</PackageVersion>
  </PropertyGroup>
</Project>
"#;
    const APP: &str = r#"<Project Sdk="Microsoft.NET.Sdk">
  <PropertyGroup>
    <PackageVersion>1.0.0</PackageVersion>
  </PropertyGroup>
  <ItemGroup>
    <ProjectReference Include="..\lib\Upper.VBproj" />
  </ItemGroup>
</Project>
"#;
    let ctx = ctx_with(&[
        ("src/lib/Upper.VBproj", LIB_UPPER),
        ("src/app/App.csproj", APP),
    ]);
    let rows = NuGetAdapter::new().discover(&ctx).expect("discovery");
    assert_eq!(rows.len(), 2, "both projects are rows");
    let app = rows.first().expect("the app row");
    let edge = app
        .deps
        .iter()
        .find(|dep| dep.internal)
        .expect("the reference resolves to the uppercase-extension member");
    assert_eq!(edge.name, "Upper");
}

/// Real-world replay finding (TwilightBoxart-shaped): a project with no
/// `<Version>` of its own inherits the nearest `Directory.Build.props`
/// literal version, and the edit site is that props file's byte span —
/// the project file keeps its bytes.
#[test]
fn a_project_inherits_the_nearest_directory_build_props_version() {
    let props = "<Project>\n  <PropertyGroup>\n    <Version>2.4.0</Version>\n  </PropertyGroup>\n</Project>\n";
    let project = r#"<Project Sdk="Microsoft.NET.Sdk">
  <PropertyGroup>
    <TargetFramework>net10.0</TargetFramework>
  </PropertyGroup>
</Project>
"#;
    let ctx = ctx_with(&[
        ("Directory.Build.props", props),
        ("src/core/Core.csproj", project),
    ]);
    let rows = NuGetAdapter::new().discover(&ctx).expect("discovery");
    assert_eq!(rows.len(), 1);
    let row = rows.first().expect("the row");
    assert_eq!(
        row.version
            .as_ref()
            .map(std::string::ToString::to_string)
            .as_deref(),
        Some("2.4.0"),
        "the inherited Directory.Build.props version plans"
    );
    let site = row
        .version_site
        .as_ref()
        .expect("the props file is the site");
    assert_eq!(site.file.as_str(), "Directory.Build.props");
    let span = site.spans.first().copied().expect("one span");
    let value = &ctx
        .file("Directory.Build.props")
        .expect("bytes")
        .get(span.start as usize..span.end as usize)
        .expect("the span is in bounds");
    assert_eq!(value, b"2.4.0");
}

/// The nearest `Directory.Build.props` wins (the `MSBuild` directory
/// scope rule): a nested props file shadows the root one.
#[test]
fn the_nearest_directory_build_props_wins() {
    let project = r#"<Project Sdk="Microsoft.NET.Sdk">
  <PropertyGroup>
    <TargetFramework>net10.0</TargetFramework>
  </PropertyGroup>
</Project>
"#;
    let ctx = ctx_with(&[
        (
            "Directory.Build.props",
            "<Project><PropertyGroup><Version>1.0.0</Version></PropertyGroup></Project>\n",
        ),
        (
            "src/Directory.Build.props",
            "<Project><PropertyGroup><Version>3.1.4</Version></PropertyGroup></Project>\n",
        ),
        ("src/app/App.csproj", project),
        ("other/Other.csproj", project),
    ]);
    let rows = NuGetAdapter::new().discover(&ctx).expect("discovery");
    let app = rows.iter().find(|row| row.name == "App").expect("App row");
    let other = rows
        .iter()
        .find(|row| row.name == "Other")
        .expect("Other row");
    assert_eq!(
        app.version.as_ref().map(std::string::ToString::to_string),
        Some("3.1.4".to_owned()),
        "the nested props shadows the root one"
    );
    assert_eq!(
        app.version_site
            .as_ref()
            .map(|site| site.file.as_str().to_owned()),
        Some("src/Directory.Build.props".to_owned())
    );
    assert_eq!(
        other.version.as_ref().map(std::string::ToString::to_string),
        Some("1.0.0".to_owned())
    );
}

/// A non-canonical inherited version (a NuGet-only spelling) is warned
/// and never planned — the recipe's non-canonical posture propagates to
/// the imported value.
#[test]
fn a_non_canonical_inherited_version_is_warned() {
    let project = r#"<Project Sdk="Microsoft.NET.Sdk">
  <PropertyGroup>
    <TargetFramework>net10.0</TargetFramework>
  </PropertyGroup>
</Project>
"#;
    let ctx = ctx_with(&[
        (
            "Directory.Build.props",
            "<Project><PropertyGroup><Version>1.2.3.4</Version></PropertyGroup></Project>\n",
        ),
        ("src/app/App.csproj", project),
    ]);
    let rows = NuGetAdapter::new().discover(&ctx).expect("discovery");
    let row = rows.first().expect("the row");
    assert!(row.version.is_none(), "a four-part version never plans");
    assert!(
        row.warnings
            .iter()
            .any(|w| w.code == "non-canonical-version"
                && w.message.contains("Directory.Build.props")),
        "the inherited spelling is warned: {:?}",
        row.warnings
    );
}

/// Real-world replay finding (slngen-shaped): a central package row
/// whose version is an `MSBuild` property expression with no same-file
/// literal definition is kept as raw text (never rewritten, never
/// cascaded) and flagged.
#[test]
fn a_central_row_property_expression_is_warned() {
    let props = r#"<Project>
  <PropertyGroup>
    <ManagePackageVersionsCentrally>true</ManagePackageVersionsCentrally>
  </PropertyGroup>
  <ItemGroup>
    <PackageVersion Include="Microsoft.Build" Version="$(MicrosoftBuildPackageVersion)" />
  </ItemGroup>
</Project>
"#;
    let project = r#"<Project Sdk="Microsoft.NET.Sdk">
  <PropertyGroup>
    <Version>1.0.0</Version>
  </PropertyGroup>
  <ItemGroup>
    <PackageReference Include="Microsoft.Build" />
  </ItemGroup>
</Project>
"#;
    let ctx = ctx_with(&[
        ("Directory.Packages.props", props),
        ("src/app/App.csproj", project),
    ]);
    let rows = NuGetAdapter::new().discover(&ctx).expect("discovery");
    let row = rows.first().expect("the row");
    let dep = row
        .deps
        .iter()
        .find(|dep| dep.name == "Microsoft.Build")
        .expect("the dep");
    assert_eq!(
        dep.req,
        ReqSpec::Other {
            raw: "$(MicrosoftBuildPackageVersion)".to_owned().into()
        }
    );
    assert!(
        row.warnings
            .iter()
            .any(|w| w.code == "unevaluated-property" && w.message.contains("Microsoft.Build")),
        "the property expression is warned: {:?}",
        row.warnings
    );
}

/// A central row naming a literal property defined in the same file
/// resolves to that property value; the edit site is the property's
/// value span and no `unevaluated-property` warning fires.
#[test]
fn a_central_row_same_file_property_resolves() {
    let props = r#"<Project>
  <PropertyGroup>
    <ManagePackageVersionsCentrally>true</ManagePackageVersionsCentrally>
    <MicrosoftBuildPackageVersion>17.14.28</MicrosoftBuildPackageVersion>
  </PropertyGroup>
  <ItemGroup>
    <PackageVersion Include="Microsoft.Build" Version="$(MicrosoftBuildPackageVersion)" />
  </ItemGroup>
</Project>
"#;
    let project = r#"<Project Sdk="Microsoft.NET.Sdk">
  <PropertyGroup>
    <Version>1.0.0</Version>
  </PropertyGroup>
  <ItemGroup>
    <PackageReference Include="Microsoft.Build" />
  </ItemGroup>
</Project>
"#;
    let ctx = ctx_with(&[
        ("Directory.Packages.props", props),
        ("src/app/App.csproj", project),
    ]);
    let rows = NuGetAdapter::new().discover(&ctx).expect("discovery");
    let row = rows.first().expect("the row");
    let dep = row
        .deps
        .iter()
        .find(|dep| dep.name == "Microsoft.Build")
        .expect("the dep");
    assert_eq!(
        dep.req,
        ReqSpec::Other {
            raw: "17.14.28".to_owned().into()
        },
        "the property literal resolves"
    );
    assert!(
        !row.warnings
            .iter()
            .any(|w| w.code == "unevaluated-property"),
        "no unevaluated-property warning: {:?}",
        row.warnings
    );
    let site = dep.site.clone();
    let span = site.spans.first().copied().expect("the property site");
    assert_eq!(
        props.get(span.start as usize..span.end as usize),
        Some("17.14.28"),
        "the edit site is the property value span"
    );
}

/// A conditioned project `<Version>` leaves the pack-time version
/// indeterminate — it must never fall through to the inherited
/// `Directory.Build.props` value (review catch).
#[test]
fn a_conditioned_project_version_does_not_inherit_directory_build_props() {
    let props = "<Project><PropertyGroup><Version>1.0.0</Version></PropertyGroup></Project>\n";
    let project = r#"<Project Sdk="Microsoft.NET.Sdk">
  <PropertyGroup Condition="'$(Configuration)' == 'Release'">
    <Version>2.5.0</Version>
  </PropertyGroup>
  <PropertyGroup>
    <TargetFramework>net10.0</TargetFramework>
  </PropertyGroup>
</Project>
"#;
    let ctx = ctx_with(&[
        ("Directory.Build.props", props),
        ("src/app/App.csproj", project),
    ]);
    let rows = NuGetAdapter::new().discover(&ctx).expect("discovery");
    let row = rows.first().expect("the row");
    assert!(
        row.version.is_none(),
        "a conditioned own version never falls through to the imported value: {:?}",
        row.version
    );
    assert!(
        row.version_site.is_none(),
        "no edit site is planned for an indeterminate version"
    );
    assert!(
        row.warnings.iter().any(|w| w.code == "ignored-section"),
        "the conditioned block is still warned: {:?}",
        row.warnings
    );
}

/// A Nerdbank.GitVersioning project: `version.json` names `major.minor`
/// and the git version height supplies the third component (the
/// documented version.json format), so the version is called out with
/// its own warning instead of the generic no-version one — the row
/// stays unpublished and never rewritten.
#[test]
fn an_nbgv_version_json_project_is_warned_nbgv_version() {
    let ctx = ctx_with(&[
        (
            "version.json",
            r#"{
  "$schema": "https://raw.githubusercontent.com/Aarnott/Nerdbank.GitVersioning/master/src/NerdBank.GitVersioning/version.schema.json",
  "version": "13.0",
  "buildNumberOffset": -1
}
"#,
        ),
        (
            "src/Tool/Tool.csproj",
            r#"<Project Sdk="Microsoft.NET.Sdk">
  <PropertyGroup>
    <TargetFramework>net10.0</TargetFramework>
  </PropertyGroup>
</Project>
"#,
        ),
    ]);
    let rows = NuGetAdapter::new().discover(&ctx).expect("discovery");
    assert_eq!(rows.len(), 1);
    let row = rows.first().expect("the row");
    assert!(row.version.is_none());
    assert!(row.version_site.is_none());
    let warning = row
        .warnings
        .iter()
        .find(|w| w.code == "nbgv-version")
        .expect("the NBGV version is named");
    assert!(warning.message.contains("version.json"));
    assert!(
        !row.warnings.iter().any(|w| w.code == "no-version"),
        "the generic no-version warning is replaced: {:?}",
        row.warnings
    );
}

/// The NBGV schema reference alone (no NBGV-only property) identifies
/// the file too.
#[test]
fn an_nbgv_schema_only_version_json_is_recognized() {
    let ctx = ctx_with(&[
        (
            "version.json",
            r#"{
  "$schema": "https://raw.githubusercontent.com/Aarnott/Nerdbank.GitVersioning/master/src/NerdBank.GitVersioning/version.schema.json",
  "version": "1.2"
}
"#,
        ),
        (
            "Tool.csproj",
            r#"<Project Sdk="Microsoft.NET.Sdk">
  <PropertyGroup>
    <TargetFramework>net10.0</TargetFramework>
  </PropertyGroup>
</Project>
"#,
        ),
    ]);
    let rows = NuGetAdapter::new().discover(&ctx).expect("discovery");
    let row = rows.first().expect("the row");
    assert!(row.version.is_none());
    assert!(
        row.warnings.iter().any(|w| w.code == "nbgv-version"),
        "the schema reference identifies the file: {:?}",
        row.warnings
    );
}

/// An unrelated `version.json` (no NBGV schema reference or property)
/// is not a version source: the row keeps the generic no-version
/// warning.
#[test]
fn an_unrelated_version_json_keeps_the_no_version_warning() {
    let ctx = ctx_with(&[
        ("version.json", r#"{"version": "1.0.0", "name": "app"}"#),
        (
            "Tool.csproj",
            r#"<Project Sdk="Microsoft.NET.Sdk">
  <PropertyGroup>
    <TargetFramework>net10.0</TargetFramework>
  </PropertyGroup>
</Project>
"#,
        ),
    ]);
    let rows = NuGetAdapter::new().discover(&ctx).expect("discovery");
    let row = rows.first().expect("the row");
    assert!(row.version.is_none());
    assert!(row.warnings.iter().any(|w| w.code == "no-version"));
    assert!(!row.warnings.iter().any(|w| w.code == "nbgv-version"));
}
