//! [`EcosystemAdapter`] implementation for `NuGet` (M8, the §17 `NuGet`
//! cell — the next listed cell after the shipped `Maven/Gradle` half
//! (ADR-0058), ADR-0059).
//!
//! Parses SDK-style project files (`.csproj`, `.vbproj`, `.fsproj`)
//! with the hand-rolled scanner of
//! [`grammar`] at the VERIFIED reference grammar
//! (`docs/research/nuget-grammars.md`, from `learn.microsoft.com`: the
//! pack-target property table, the package-versioning reference, the
//! project-SDK overview, the customize-by-directory page). Versions are
//! manifest rows under the pack target's documented resolution —
//! *"`PackageVersion` ... Default is the value of `$(Version)`"* — but
//! under `NuGet`'s own version grammar, not semver (`NuGetVersion`
//! *"only requires the major segment to be defined"*: `1`, `1.0`,
//! `1.0.0.0` are all accepted): the adapter applies the PEP 440
//! discipline of ADR-0056 — only semver-parseable spellings are
//! canonical (planned with an editable site); every `NuGet`-specific
//! spelling (`1.0.0.0`, a two-component `1.0`, a
//! `VersionPrefix`/`VersionSuffix` composite) is
//! recognized-but-non-canonical — **warned, unpublishable, no edit
//! site, never rewritten**.
//!
//! The package identity follows the documented chain — `PackageId`
//! defaults to *"the `AssemblyName` or directory name as the name of
//! the package"*, `AssemblyName` to the project file's stem — evaluated
//! per project file. Every `.csproj` declaring an SDK (the `Sdk`
//! attribute or the top-level `<Sdk>` element) is a package; a classic
//! (non-SDK) project file is consumed unmodeled (its metadata may live
//! outside the file). Conditions are build evaluation semantics
//! (documented on `PropertyGroup`/`ItemGroup`/properties): a conditioned
//! value never plans a row or an edge.
//!
//! Internal edges are the path-proven ones: a `<ProjectReference
//! Include="..\Lib\Lib.csproj"/>` whose normalized path names a
//! discovered member's manifest (*"Project to project references are
//! considered by default as `NuGet` package references"*), and a
//! `<PackageReference>` whose `Include` names a discovered member's
//! package identity (case-insensitive, the `NuGet` identity rule) —
//! the edge onto that member. Every other `<PackageReference>` resolves
//! through registry sources and stays external. Under Central Package
//! Management a version-less row takes the version of its nearest
//! `Directory.Packages.props` row, whose version text is the edit site
//! (the `.csproj` keeps its bytes). Shared
//! `Directory.Build.props`/`Directory.Build.targets` imports are
//! consumed unmodeled with a per-project warning.
//!
//! `NuGet` publishing rides the documented `dotnet` two-step flow
//! (the §17 cell's argv arm, ADR-0059 continued —
//! [`publish::dotnet_pack_args`] / [`publish::dotnet_push_args`], the
//! VERIFIED grammar in `docs/research/nuget-grammars.md` §11): the
//! push reference states the split itself — *"The command pushes an
//! existing package. It doesn't create a package. To create a package,
//! use `dotnet pack`."* Rows are `publishable` at the documented
//! packability gate (`<IsPackable>false</IsPackable>` keeps the row
//! unpublishable, §10); the credential rides the documented
//! `NUGET_API_KEY` environment pair (I7 — the argv never carries it).

use halyard_core::EcosystemAdapter;
use halyard_core::discover::{
    DiscoverCtx, DiscoverError, DiscoveryWarning, Facets, ManifestFormat, RawDep, RawPackage,
    RawVersionSource,
};
use halyard_core::package::{DepKind, Ecosystem, ManifestSite, RelPath, ReqSpec};
use semver::Version;

pub mod central;
pub mod edit;
pub mod grammar;
// The §17 cell's publish argv arm (ADR-0059): the shell spawns, the
// adapter owns the tool grammar — the `refresh_command` convention.
pub mod publish;
pub use publish::{dotnet_pack_args, dotnet_push_args};

/// The release version the `.csproj` **bytes** carry — the
/// semver-canonical pairing text when the project's pack version
/// (`PackageVersion`, else `Version`) is a canonical spelling, `None`
/// otherwise (non-semver `NuGet` spellings never pair; the documented
/// HEAD fallback governs). The probe input the tag-target pinpoint walk
/// consumes for the nuget ecosystem (see
/// `halyard_git::tag_target::ManifestVersionProbe`; the git engine
/// never parses manifests itself).
#[must_use]
pub fn manifest_version(bytes: &[u8]) -> Option<String> {
    let text = std::str::from_utf8(bytes).ok()?;
    let csproj = grammar::parse_csproj(text, "project.csproj").ok()?;
    let field = csproj
        .package_version
        .as_ref()
        .or(csproj.version.as_ref())?;
    Version::parse(&field.text).ok().map(|_| field.text.clone())
}

/// The nuget-family adapter (§7.3 discovery + manifest-edit subset).
#[derive(Clone, Copy, Debug, Default)]
pub struct NuGetAdapter;

impl NuGetAdapter {
    /// New adapter.
    pub fn new() -> Self {
        Self
    }
}

/// One parsed candidate manifest (plain data before row assembly).
struct Parsed {
    /// The parsed csproj.
    csproj: grammar::Csproj,
    /// The manifest's repo-relative path.
    manifest: String,
    /// The project's repo-relative directory ("" = the repository root).
    dir: String,
    /// The manifest file's stem (the identity chain's last step).
    stem: String,
}

impl EcosystemAdapter for NuGetAdapter {
    fn id(&self) -> &'static str {
        "nuget"
    }

    fn discover(&self, ctx: &DiscoverCtx) -> Result<Vec<RawPackage>, DiscoverError> {
        // The candidate manifests: every SDK-style project file
        // (`.csproj`/`.vbproj`/`.fsproj`) the committed tree carries, in
        // the context's sorted order (§6.1 merge determinism).
        let paths: Vec<String> = ctx
            .tree()
            .filter(|path| is_project_file(path))
            .map(ToOwned::to_owned)
            .collect();
        if paths.is_empty() {
            return Ok(Vec::new());
        }
        // The shared property files: consumed unmodeled, warned per
        // project (§7 of the research note — the imported values are
        // evaluation semantics).
        let shared_props = ctx.tree().any(|path| {
            path == "Directory.Build.props"
                || path == "Directory.Build.targets"
                || path.ends_with("/Directory.Build.props")
                || path.ends_with("/Directory.Build.targets")
        });

        // The central package management files (CPM): every
        // `Directory.Packages.props` in the tree, parsed once. A
        // project resolves its nearest one walking up its directory
        // (the NuGet scope rule), and only a version-less
        // `<PackageReference>` row under `ManagePackageVersionsCentrally`
        // borrows the row's version. A props file that is not UTF-8
        // (MSBuild also reads UTF-16 props) is consumed unmodeled — it
        // never fails discovery for the whole repository.
        let mut central: std::collections::BTreeMap<String, central::CentralProps> =
            std::collections::BTreeMap::new();
        for path in ctx.tree().filter(|path| {
            *path == "Directory.Packages.props" || path.ends_with("/Directory.Packages.props")
        }) {
            let bytes = ctx.file(path).ok_or_else(|| DiscoverError::Io {
                path: path.to_owned(),
                message: "the central props file left the committed tree mid-discovery".to_owned(),
            })?;
            let Ok(text) = std::str::from_utf8(bytes) else {
                continue;
            };
            central.insert(path.to_owned(), central::parse_central_props(text));
        }

        // The shared property files: every `Directory.Build.props` in
        // the tree, parsed once (the documented directory-scoped import
        // — the nearest one wins). Only its literal pack-version
        // properties are modeled; the rest of its property surface is
        // evaluation semantics and stays warned. A props file that is
        // not UTF-8 or does not parse is consumed unmodeled.
        let mut build_props: std::collections::BTreeMap<String, grammar::Csproj> =
            std::collections::BTreeMap::new();
        for path in ctx.tree().filter(|path| {
            *path == "Directory.Build.props" || path.ends_with("/Directory.Build.props")
        }) {
            let Some(bytes) = ctx.file(path) else {
                continue;
            };
            let Ok(text) = std::str::from_utf8(bytes) else {
                continue;
            };
            if let Ok(props) = grammar::parse_csproj(text, path) {
                build_props.insert(path.to_owned(), props);
            }
        }

        let mut parsed: Vec<Parsed> = Vec::new();
        for path in &paths {
            let bytes = ctx.file(path).ok_or_else(|| DiscoverError::Io {
                path: path.clone(),
                message: "the manifest left the committed tree mid-discovery".to_owned(),
            })?;
            let text = utf8(bytes, path)?;
            let csproj = grammar::parse_csproj(text, path)?;
            let dir = dir_of(path);
            let stem = stem_of(path);
            parsed.push(Parsed {
                csproj,
                manifest: path.clone(),
                dir,
                stem,
            });
        }

        // The identity map: the planning members' manifest paths →
        // identity names (the ProjectReference resolution target; a
        // conditioned project plans no row and carries no identity).
        let identities: std::collections::BTreeMap<String, String> = parsed
            .iter()
            .filter(|project| project.csproj.sdk.is_some() && !project.csproj.conditioned_root)
            .map(|project| (project.manifest.clone(), identity_of(project).to_owned()))
            .collect();

        let mut packages = Vec::new();
        for project in &parsed {
            let central_scope = nearest_central(&project.dir, &central);
            let inherited = nearest_build_props(&project.dir, &build_props);
            if let Some(row) = row(
                project,
                &identities,
                ctx,
                shared_props,
                central_scope,
                inherited,
            )? {
                packages.push(row);
            }
        }
        Ok(packages)
    }

    fn edit_versions(
        &self,
        file: &RelPath,
        content: &[u8],
        patches: &[halyard_core::plan::PlanPatch],
    ) -> Result<halyard_core::edit::EditOutcome, halyard_core::edit::EditFailure> {
        edit::edit_versions(file, content, patches)
    }
}

/// The identity chain (§2 of the research note): `<PackageId>` →
/// `<AssemblyName>` → the manifest file's stem.
fn identity_of(project: &Parsed) -> &str {
    if let Some(field) = project.csproj.package_id.as_ref() {
        return field.text.as_str();
    }
    if let Some(field) = project.csproj.assembly_name.as_ref() {
        return field.text.as_str();
    }
    project.stem.as_str()
}

/// The nearest `Directory.Packages.props` to a project directory (the
/// directory itself first, then each ancestor up to the repository
/// root) — the CPM scope rule.
fn nearest_central<'a>(
    dir: &str,
    central: &'a std::collections::BTreeMap<String, central::CentralProps>,
) -> Option<(&'a str, &'a central::CentralProps)> {
    let mut scope = dir;
    loop {
        let candidate = if scope.is_empty() {
            "Directory.Packages.props".to_owned()
        } else {
            format!("{scope}/Directory.Packages.props")
        };
        if let Some((path, props)) = central.get_key_value(&candidate) {
            return Some((path.as_str(), props));
        }
        if scope.is_empty() {
            return None;
        }
        scope = scope.rsplit_once('/').map_or("", |(parent, _)| parent);
    }
}

/// The nearest `Directory.Build.props` to a project directory (the
/// directory itself first, then each ancestor up to the repository
/// root) — the `MSBuild` directory-scoped import rule.
fn nearest_build_props<'a>(
    dir: &str,
    build_props: &'a std::collections::BTreeMap<String, grammar::Csproj>,
) -> Option<(&'a str, &'a grammar::Csproj)> {
    let mut scope = dir;
    loop {
        let candidate = if scope.is_empty() {
            "Directory.Build.props".to_owned()
        } else {
            format!("{scope}/Directory.Build.props")
        };
        if let Some((path, props)) = build_props.get_key_value(&candidate) {
            return Some((path.as_str(), props));
        }
        if scope.is_empty() {
            return None;
        }
        scope = scope.rsplit_once('/').map_or("", |(parent, _)| parent);
    }
}

/// Builds one raw package row from a parsed project (§6.1 merge row);
/// `None` for the declines (a classic project file, a conditioned
/// root).
fn row(
    project: &Parsed,
    identities: &std::collections::BTreeMap<String, String>,
    ctx: &DiscoverCtx,
    shared_props: bool,
    central_scope: Option<(&str, &central::CentralProps)>,
    inherited: Option<(&str, &grammar::Csproj)>,
) -> Result<Option<RawPackage>, DiscoverError> {
    let csproj = &project.csproj;
    if csproj.conditioned_root {
        // The whole file may not apply (a conditioned `<Project>` is
        // legal MSBuild): consumed unmodeled, no row.
        return Ok(None);
    }
    if csproj.sdk.is_none() {
        // A classic (non-SDK) project: its metadata may live outside
        // the file — the orphan-manifest posture (the Maven skip).
        return Ok(None);
    }
    let owner = identity_of(project).to_owned();

    let mut warnings: Vec<DiscoveryWarning> = Vec::new();
    for scan in &csproj.warnings {
        warnings.push(DiscoveryWarning {
            code: scan.code,
            subject: owner.clone(),
            message: scan.message.clone(),
        });
    }
    if shared_props {
        warnings.push(DiscoveryWarning {
            code: "ignored-section",
            subject: owner.clone(),
            message: "a Directory.Build.props/Directory.Build.targets import is in the \
                      tree — the nearest Directory.Build.props' literal pack version is \
                      inherited when the project declares none; other imported property \
                      values are evaluation semantics a plan does not evaluate"
                .to_owned(),
        });
    }
    if csproj.unpackable {
        warnings.push(DiscoveryWarning {
            code: "not-packable",
            subject: owner.clone(),
            message: "<IsPackable>false</IsPackable> — the project cannot pack; the row \
                      versions and tags and never publishes"
                .to_owned(),
        });
    }

    // The pack version (§3 of the research note): `PackageVersion` →
    // `Version` → the `VersionPrefix`/`VersionSuffix` composite → none.
    let manifest = rel_path(&project.manifest)?;
    let nbgv = nearest_nbgv_version_file(ctx, &project.dir);
    let (version_value, version_site) = resolve_version(
        csproj,
        inherited,
        &manifest,
        &owner,
        nbgv.as_deref(),
        &mut warnings,
    );
    let deps = reference_deps(
        project,
        identities,
        ctx,
        &manifest,
        &owner,
        central_scope,
        &mut warnings,
    )?;

    Ok(Some(RawPackage {
        name: owner,
        ecosystem: Ecosystem::Nuget,
        root: project.dir.clone(),
        manifest: project.manifest.clone(),
        version: version_value,
        version_source: RawVersionSource::Local,
        // ADR-0059 continued: the `dotnet` argv arm landed (the
        // documented pack/push grammar, `publish::dotnet_push_args`) —
        // the row publishes through the documented packability gate
        // (§10 of the research note: *"IsPackable — A Boolean value
        // that specifies whether the project can be packed. The
        // default value is `true`."*); `<IsPackable>false</IsPackable>`
        // keeps the row unpublishable.
        publishable: !csproj.unpackable,
        deps,
        tag_template: None,
        changelog: None,
        version_site,
        include: halyard_core::package::PathFilter::new(Vec::new(), Vec::new()),
        facets: Facets {
            cdylib: false,
            wasm_bindgen: false,
            napi: false,
        },
        warnings,
    }))
}

/// The pack version's value and edit site: canonical semver pairs with
/// the element's span (the site the plan's patch lands on); every
/// `NuGet`-legal spelling the plan contract cannot render is warned,
/// unpublishable, never rewritten.
fn resolve_version(
    csproj: &grammar::Csproj,
    inherited: Option<(&str, &grammar::Csproj)>,
    manifest: &RelPath,
    owner: &str,
    nbgv: Option<&str>,
    warnings: &mut Vec<DiscoveryWarning>,
) -> (Option<Version>, Option<ManifestSite>) {
    let slot = csproj
        .package_version
        .as_ref()
        .or(csproj.version.as_ref())
        .cloned();
    if let Some(field) = slot {
        if let Ok(value) = Version::parse(&field.text) {
            let site = ManifestSite {
                file: manifest.clone(),
                spans: vec![field.span],
            };
            return (Some(value), Some(site));
        }
        warnings.push(DiscoveryWarning {
            code: "non-canonical-version",
            subject: owner.to_owned(),
            message: format!(
                "version {:?} is a NuGet spelling the plan contract cannot render \
                 (NuGetVersion accepts \"1.0\", \"1.0.0.0\" and build metadata as \
                 equal); package treated as unpublishable and never rewritten",
                field.text
            ),
        });
        return (None, None);
    }
    if csproj.version_prefix.is_some() || csproj.version_suffix.is_some() {
        warnings.push(DiscoveryWarning {
            code: "non-canonical-version",
            subject: owner.to_owned(),
            message: "the version resolves through the VersionPrefix/VersionSuffix \
                      composite — evaluation semantics a plan does not compute; package \
                      treated as unpublishable and never rewritten"
                .to_owned(),
        });
        return (None, None);
    }
    // A conditioned/tainted own version property leaves the pack-time
    // version indeterminate: never fall through to the imported
    // `Directory.Build.props` value (MSBuild may pick either).
    if csproj.version_shadowed {
        warnings.push(DiscoveryWarning {
            code: "no-version",
            subject: owner.to_owned(),
            message: "the project declares a conditioned version property — the pack-time \
                      version is indeterminate and no imported value is planned"
                .to_owned(),
        });
        return (None, None);
    }
    // The project declares no version of its own: the nearest
    // `Directory.Build.props` is the MSBuild import that supplies the
    // defaults — its literal `<PackageVersion>`/`<Version>` is the
    // inherited site (the props file carries the bytes the plan edits).
    if let Some((props_path, props)) = inherited {
        let slot = props
            .package_version
            .as_ref()
            .or(props.version.as_ref())
            .cloned();
        if let Some(field) = slot {
            if let Ok(value) = Version::parse(&field.text) {
                if let Ok(file) = rel_path(props_path) {
                    return (
                        Some(value),
                        Some(ManifestSite {
                            file,
                            spans: vec![field.span],
                        }),
                    );
                }
            } else {
                warnings.push(DiscoveryWarning {
                    code: "non-canonical-version",
                    subject: owner.to_owned(),
                    message: format!(
                        "version {:?} imported from {} is a spelling the plan contract \
                         cannot render; package treated as unpublishable and never \
                         rewritten",
                        field.text, props_path
                    ),
                });
                return (None, None);
            }
        }
        if props.version_prefix.is_some() || props.version_suffix.is_some() {
            warnings.push(DiscoveryWarning {
                code: "non-canonical-version",
                subject: owner.to_owned(),
                message: format!(
                    "the version resolves through the VersionPrefix/VersionSuffix \
                     composite imported from {props_path} — evaluation semantics a plan \
                     does not compute; package treated as unpublishable and never \
                     rewritten"
                ),
            });
            return (None, None);
        }
    }
    warn_no_version(owner, nbgv, warnings);
    (None, None)
}

/// The no-version warning: Nerdbank.GitVersioning gets its own code
/// (the version file's "version" names the release line and the git
/// version height supplies the next component — a history computation
/// a manifest planner does not perform); every other project keeps the
/// generic `no-version`.
fn warn_no_version(owner: &str, nbgv: Option<&str>, warnings: &mut Vec<DiscoveryWarning>) {
    if let Some(version_json) = nbgv {
        warnings.push(DiscoveryWarning {
            code: "nbgv-version",
            subject: owner.to_owned(),
            message: format!(
                "the version is computed by Nerdbank.GitVersioning from {version_json}: its \
                 version field names the release line and the git version height supplies \
                 the next component — evaluation semantics a plan does not compute; package \
                 treated as unpublished"
            ),
        });
        return;
    }
    warnings.push(DiscoveryWarning {
        code: "no-version",
        subject: owner.to_owned(),
        message: "no <PackageVersion> or <Version> in the project and no inherited \
                  Directory.Build.props value; package treated as unpublished"
            .to_owned(),
    });
}

/// The nearest Nerdbank.GitVersioning `version.json` above a project
/// directory (the directory itself first, then each ancestor up to the
/// repository root — the documented placement at the repo root or a
/// parent directory). Only a file carrying NBGV's own schema reference
/// or properties counts, so an unrelated `version.json` is never read
/// as a version source.
fn nearest_nbgv_version_file(ctx: &DiscoverCtx, dir: &str) -> Option<String> {
    let mut scope = dir;
    loop {
        let candidate = if scope.is_empty() {
            "version.json".to_owned()
        } else {
            format!("{scope}/version.json")
        };
        if let Some(bytes) = ctx.file(&candidate)
            && let Ok(text) = std::str::from_utf8(bytes)
            && is_nbgv_version_json(text)
        {
            return Some(candidate);
        }
        if scope.is_empty() {
            return None;
        }
        scope = scope.rsplit_once('/').map_or("", |(parent, _)| parent);
    }
}

/// Whether a `version.json` body is a Nerdbank.GitVersioning version
/// file: a `version` field plus the project's own schema reference or
/// one of its distinct properties.
fn is_nbgv_version_json(text: &str) -> bool {
    if !text.contains("\"version\"") {
        return false;
    }
    let lower = text.to_ascii_lowercase();
    let schema = lower.contains("\"$schema\"") && lower.contains("nerdbank.gitversioning");
    schema
        || [
            "\"versionHeightOffset\"",
            "\"versionHeightOffsetAppliesTo\"",
            "\"assemblyVersion\"",
            "\"publicReleaseRefSpec\"",
            "\"buildNumberOffset\"",
            "\"cloudBuild\"",
            "\"versionIncrement\"",
            "\"pathFilters\"",
            "\"nugetPackageVersion\"",
            "\"semVer1NumericIdentifierPadding\"",
            "\"gitCommitIdShortFixedLength\"",
            "\"gitCommitIdShortAutoMinimum\"",
            "\"gitCommitIdIncludeDirty\"",
        ]
        .iter()
        .any(|marker| text.contains(marker))
}

/// The reference rows: `PackageReference` (the member-identity edge
/// when its `Include` names a discovered member, registry-resolved
/// otherwise) and `ProjectReference` (the path-proven internal edge).
fn reference_deps(
    project: &Parsed,
    identities: &std::collections::BTreeMap<String, String>,
    ctx: &DiscoverCtx,
    manifest: &RelPath,
    owner: &str,
    central_scope: Option<(&str, &central::CentralProps)>,
    warnings: &mut Vec<DiscoveryWarning>,
) -> Result<Vec<RawDep>, DiscoverError> {
    let mut deps = package_reference_deps(
        project,
        identities,
        manifest,
        owner,
        central_scope,
        warnings,
    )?;
    if let Some((path, props)) = central_scope.filter(|(_, props)| props.manage_centrally) {
        // A `<GlobalPackageReference>` row in the nearest props file
        // applies to every project in its scope; the edit site is the
        // row's version text in the props file.
        let props_path = rel_path(path)?;
        for row in &props.globals {
            let member = identities
                .values()
                .find(|name| name.eq_ignore_ascii_case(&row.include));
            deps.push(RawDep {
                name: member.cloned().unwrap_or_else(|| row.include.clone()),
                kind: DepKind::Normal,
                req: ReqSpec::Other {
                    raw: halyard_core::BString::from(row.version.as_str()),
                },
                site: ManifestSite {
                    file: props_path.clone(),
                    spans: vec![row.version_span],
                },
                raw: halyard_core::BString::from(row.version.as_str()),
                internal: member.is_some(),
            });
        }
    }
    project_reference_deps(
        project, identities, ctx, manifest, owner, &mut deps, warnings,
    )?;
    Ok(deps)
}

/// The `<PackageReference>` rows: the range text rides verbatim
/// (`ReqSpec::Other`, the Maven posture). A `VersionOverride`
/// attribute wins over the row's own `Version` (the CPM escape hatch),
/// and a version-less row under `ManagePackageVersionsCentrally` takes
/// the version of its `Directory.Packages.props` row — the edit site is
/// whichever version text supplied it (the `.csproj` keeps its bytes
/// when the central row did). A row whose `Include` names a discovered
/// member's package identity (case-insensitive, the `NuGet` identity
/// rule) is the internal edge onto that member; every other row
/// resolves through registry sources and stays external.
fn package_reference_deps(
    project: &Parsed,
    identities: &std::collections::BTreeMap<String, String>,
    manifest: &RelPath,
    owner: &str,
    central_scope: Option<(&str, &central::CentralProps)>,
    warnings: &mut Vec<DiscoveryWarning>,
) -> Result<Vec<RawDep>, DiscoverError> {
    let central = central_scope.filter(|(_, props)| props.manage_centrally);
    let mut deps = Vec::new();
    for row in &project.csproj.package_refs {
        let Some(include) = row.include.as_ref() else {
            warnings.push(DiscoveryWarning {
                code: "external-dep",
                subject: owner.to_owned(),
                message: "a <PackageReference> row without an Include attribute is \
                          corrupt and is consumed unmodeled"
                    .to_owned(),
            });
            continue;
        };
        // The row's own version text: `VersionOverride` (the CPM
        // per-project escape hatch) wins over `Version`. An unmodeled
        // element-body child (conditioned or tainted) leaves the row's
        // version indeterminate: no attribute or central fallback.
        let shadowed = row.version_shadowed || row.version_override_shadowed;
        let own = if shadowed {
            None
        } else {
            row.version_override.as_ref().or(row.version.as_ref())
        };
        let central_row = if shadowed {
            None
        } else if let (None, Some((path, props))) = (own, central) {
            props
                .version_of(&include.text)
                .map(|version| (path, version))
        } else {
            None
        };
        let (raw, site) = if let Some((path, version)) = central_row {
            if version.version.contains("$(") {
                warnings.push(DiscoveryWarning {
                    code: "unevaluated-property",
                    subject: owner.to_owned(),
                    message: format!(
                        "the central version row for {:?} is the MSBuild expression {:?} — \
                         property evaluation is not modeled; the row keeps its raw text \
                         and is never rewritten or cascaded",
                        include.text, version.version
                    ),
                });
            }
            (
                version.version.clone(),
                ManifestSite {
                    file: rel_path(path)?,
                    spans: vec![version.version_span],
                },
            )
        } else {
            let raw = own.map_or(String::new(), |version| version.text.clone());
            let spans = own.map_or_else(Vec::new, |version| vec![version.span]);
            (
                raw,
                ManifestSite {
                    file: manifest.clone(),
                    spans,
                },
            )
        };
        // The member identity is the canonical name (the edge resolves
        // onto the member); a non-member row keeps the Include text.
        let member = identities
            .values()
            .find(|name| name.eq_ignore_ascii_case(&include.text));
        deps.push(RawDep {
            name: member.cloned().unwrap_or_else(|| include.text.clone()),
            kind: DepKind::Normal,
            req: ReqSpec::Other {
                raw: halyard_core::BString::from(raw.as_str()),
            },
            site,
            raw: halyard_core::BString::from(raw.as_str()),
            internal: member.is_some(),
        });
    }
    Ok(deps)
}

/// The `<ProjectReference>` rows: the path-proven internal edge — the
/// normalized `Include` must name a discovered member's manifest; an
/// unevaluable/foreign shape warns, a missing file refuses.
fn project_reference_deps(
    project: &Parsed,
    identities: &std::collections::BTreeMap<String, String>,
    ctx: &DiscoverCtx,
    manifest: &RelPath,
    owner: &str,
    deps: &mut Vec<RawDep>,
    warnings: &mut Vec<DiscoveryWarning>,
) -> Result<(), DiscoverError> {
    for row in &project.csproj.project_refs {
        let Some(include) = row.include.as_ref() else {
            warnings.push(DiscoveryWarning {
                code: "external-dep",
                subject: owner.to_owned(),
                message: "a <ProjectReference> row without an Include attribute is \
                          corrupt and is consumed unmodeled"
                    .to_owned(),
            });
            continue;
        };
        if include.text.contains("$(") {
            warnings.push(DiscoveryWarning {
                code: "ignored-section",
                subject: owner.to_owned(),
                message: format!(
                    "a <ProjectReference> through an MSBuild expression ({:?}) is \
                     evaluation semantics — consumed unmodeled",
                    include.text
                ),
            });
            continue;
        }
        let Some(resolved) = normalize_reference(&project.dir, &include.text) else {
            return Err(DiscoverError::Glob {
                pattern: include.text.clone(),
                message: "a project reference outside the committed tree cannot be \
                          planned"
                    .to_owned(),
            });
        };
        if !is_project_file(&resolved) {
            // The Include grammar names project files; anything that is
            // not an SDK-style project file (`.csproj`/`.vbproj`/
            // `.fsproj`) is an unmodeled ecosystem shape — warned, not
            // refused.
            warnings.push(DiscoveryWarning {
                code: "ignored-section",
                subject: owner.to_owned(),
                message: format!(
                    "the project reference {resolved:?} names a project file type the \
                     cell does not plan yet — consumed unmodeled"
                ),
            });
            continue;
        }
        if let Some(name) = identities.get(&resolved) {
            deps.push(RawDep {
                name: name.clone(),
                kind: DepKind::Normal,
                req: ReqSpec::Other {
                    raw: halyard_core::BString::from(""),
                },
                site: ManifestSite {
                    file: manifest.clone(),
                    spans: vec![include.span],
                },
                raw: halyard_core::BString::from(include.text.as_str()),
                internal: true,
            });
        } else if ctx.file(&resolved).is_some() {
            // The referenced file exists but plans no row (a classic
            // project): the edge cannot be proven — consumed unmodeled.
            warnings.push(DiscoveryWarning {
                code: "ignored-section",
                subject: owner.to_owned(),
                message: format!(
                    "the project reference {resolved:?} names a file that plans no nuget \
                     row (a non-SDK project) — consumed unmodeled"
                ),
            });
        } else {
            return Err(DiscoverError::Glob {
                pattern: resolved,
                message: "a project reference to a file outside the committed tree \
                          cannot be planned"
                    .to_owned(),
            });
        }
    }
    Ok(())
}

/// Resolves one `Include` path against the referencing project's
/// directory (backslashes normalize to forward slashes; `..` climbs; a
/// rooted or escaping path refuses).
fn normalize_reference(dir: &str, include: &str) -> Option<String> {
    if include.is_empty() {
        return None;
    }
    let text = include.replace('\\', "/");
    if text.starts_with('/') {
        return None;
    }
    let mut parts: Vec<&str> = dir.split('/').filter(|part| !part.is_empty()).collect();
    for component in text.split('/') {
        match component {
            "" | "." => {}
            ".." => {
                parts.pop()?;
            }
            _ => parts.push(component),
        }
    }
    RelPath::new(&parts.join("/")).map(|rel| rel.as_str().to_owned())
}

fn rel_path(path: &str) -> Result<RelPath, DiscoverError> {
    RelPath::new(path).ok_or_else(|| DiscoverError::Manifest {
        file: path.to_owned(),
        format: ManifestFormat::Csproj,
        message: "manifest path is not a normalized repo-relative path".to_owned(),
        span: None,
    })
}

/// The repo-relative directory of a csproj path (`App.csproj` → the
/// root, `src/app/App.csproj` → `src/app`).
fn dir_of(manifest_path: &str) -> String {
    match manifest_path.rsplit_once('/') {
        Some((dir, _)) => dir.to_owned(),
        None => String::new(),
    }
}

/// The manifest file's stem (the identity chain's last step —
/// `$(AssemblyName)` defaults to the project file name without
/// extension).
fn stem_of(manifest_path: &str) -> String {
    let file = manifest_path
        .rsplit_once('/')
        .map_or(manifest_path, |(_, f)| f);
    file.rsplit_once('.')
        .filter(|(_, extension)| is_project_extension(extension))
        .map_or_else(|| file.to_owned(), |(stem, _)| stem.to_owned())
}

/// True for an SDK-style project file name (the `MSBuild` project types
/// the nuget adapter plans).
fn is_project_file(path: &str) -> bool {
    path.rsplit_once('.')
        .is_some_and(|(_, extension)| is_project_extension(extension))
}

/// True for the lowercased project-file extension.
fn is_project_extension(extension: &str) -> bool {
    extension.eq_ignore_ascii_case("csproj")
        || extension.eq_ignore_ascii_case("vbproj")
        || extension.eq_ignore_ascii_case("fsproj")
}

fn utf8<'a>(bytes: &'a [u8], file: &str) -> Result<&'a str, DiscoverError> {
    std::str::from_utf8(bytes).map_err(|_| DiscoverError::Manifest {
        file: file.to_owned(),
        format: ManifestFormat::Csproj,
        message: "manifest is not valid UTF-8".to_owned(),
        span: None,
    })
}
