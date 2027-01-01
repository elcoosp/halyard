//! Topology detection and the discovery orchestrator (§6.1, M1.5–M1.7).
//!
//! Pipeline:
//!
//! 1. [`discover_repo`] walks the repository (respecting `.gitignore`,
//!    pruning `target/` / `node_modules/` / `.git/`), reads every manifest
//!    (`Cargo.toml`, `package.json`, `pnpm-workspace.yaml`,
//!    `pyproject.toml`, `go.mod`/`go.work`, `pom.xml`,
//!    `build.gradle`/`build.gradle.kts`, SDK-style `.csproj`,
//!    `pubspec.yaml`, `.gemspec`, `Dockerfile`, `package.blood`/
//!    `workspace.blood`, `Directory.Packages.props`) plus the
//!    config-declared
//!    `[[generic]]` version files (M8 ADR-0062) into a [`DiscoverCtx`];
//!    no subprocess is ever spawned
//!    (invariant I6).
//! 2. [`discover_from_ctx`] (pure) dispatches to the registered
//!    [`EcosystemAdapter`]s in fixed order, merges the [`RawPackage`]
//!    rows into a [`Workspace`] (interning names, resolving
//!    proven-internal deps to [`DepEdge`]s, checking duplicates), builds
//!    the [`WorkspaceGraph`] and runs the §6.5 polyglot link rules.
//!
//! Determinism (invariant I3): adapters see ordered containers, member
//! directories are sorted, links are deduplicated and sorted — identical
//! inputs yield byte-identical workspaces regardless of filesystem order
//! (proptest-covered).

use std::path::Path;

use halyard_core::PkgId;
use halyard_core::discover::{
    DiscoverCtx, DiscoverError, DiscoveryWarning, EcosystemAdapter, GenericFileSpec,
    ManifestFormat, RawDep, RawPackage, RawVersionSource,
};
use halyard_core::graph::WorkspaceGraph;
use halyard_core::link::{ExplicitLinkSpec, detect_links};
use halyard_core::package::{
    DepEdge, Ecosystem, GroupId, GroupPolicy, Package, PathFilter, RelPath, TagTemplate,
    VersionSource, Workspace,
};

pub use halyard_core::graph::GraphError;

/// The discovery output: workspace, graph view and collected warnings.
#[derive(Clone, Debug)]
pub struct Discovery {
    /// The merged workspace (packages, groups, links).
    pub workspace: Workspace,
    /// CSR/topo/SCC view over the workspace (§6.6).
    pub graph: WorkspaceGraph,
    /// Non-fatal observations (§6.3), in deterministic order.
    pub warnings: Vec<DiscoveryWarning>,
}

/// Orchestrator input beyond the committed tree: explicit `[[link]]`
/// entries and the config-declared `generic` packages (M8 ADR-0062)
/// from the config layer (config itself is resolved by the M1.8 loader
/// and mapped by the caller).
#[derive(Clone, Debug, Default)]
pub struct DiscoverInput {
    /// `halyard.toml: [[link]]` entries, ecosystem-agnostic form.
    pub links: Vec<ExplicitLinkSpec>,
    /// `halyard.toml: [[generic]]` entries, validated by the loader
    /// (`E-CFG-GENERIC`): one entry is one config-declared package over
    /// a regex-edited version file.
    pub generic: Vec<GenericFileSpec>,
}

/// One registered adapter with its fixed ecosystem mapping (§6.1 merge
/// order: cargo first).
struct AdapterEntry {
    ecosystem: Ecosystem,
    adapter: Box<dyn EcosystemAdapter>,
}

/// Adapters in fixed dispatch order.
fn adapters() -> Vec<AdapterEntry> {
    vec![
        AdapterEntry {
            ecosystem: Ecosystem::Cargo,
            adapter: Box::new(halyard_eco_cargo::CargoAdapter::new()),
        },
        AdapterEntry {
            ecosystem: Ecosystem::Npm,
            adapter: Box::new(halyard_eco_npm::NpmAdapter::new()),
        },
        // M8 step 1 (ADR-0056): the pypi adapter joins the fixed
        // dispatch order after npm (§6.1 merge order: cargo first).
        AdapterEntry {
            ecosystem: Ecosystem::PyPi,
            adapter: Box::new(halyard_eco_pypi::PyPiAdapter::new()),
        },
        // M8 (ADR-0057): the go adapter joins the fixed dispatch order
        // after pypi (§6.1 merge order: cargo first).
        AdapterEntry {
            ecosystem: Ecosystem::Go,
            adapter: Box::new(halyard_eco_gomod::GoModAdapter::new()),
        },
        // M8 (ADR-0058): the maven adapter joins the fixed dispatch
        // order after go (§6.1 merge order: cargo first).
        AdapterEntry {
            ecosystem: Ecosystem::Maven,
            adapter: Box::new(halyard_eco_maven::MavenAdapter::new()),
        },
        // M8 (ADR-0059): the nuget adapter joins the fixed dispatch
        // order after maven (§6.1 merge order: cargo first).
        AdapterEntry {
            ecosystem: Ecosystem::Nuget,
            adapter: Box::new(halyard_eco_nuget::NuGetAdapter::new()),
        },
        // M8 (ADR-0060): the dart adapter joins the fixed dispatch
        // order after nuget (§6.1 merge order: cargo first).
        AdapterEntry {
            ecosystem: Ecosystem::Dart,
            adapter: Box::new(halyard_eco_dart::DartAdapter::new()),
        },
        // M8 (ADR-0061): the rubygems adapter joins the fixed dispatch
        // order after dart (§6.1 merge order: cargo first).
        AdapterEntry {
            ecosystem: Ecosystem::RubyGems,
            adapter: Box::new(halyard_eco_rubygems::RubyGemsAdapter::new()),
        },
        // M8 (ADR-0063): the docker adapter joins the fixed dispatch
        // order after rubygems (§6.1 merge order: cargo first).
        AdapterEntry {
            ecosystem: Ecosystem::Docker,
            adapter: Box::new(halyard_eco_docker::DockerAdapter::new()),
        },
        // M8 (ADR-0064): the blood adapter joins the fixed dispatch
        // order after docker (§6.1 merge order: cargo first).
        AdapterEntry {
            ecosystem: Ecosystem::Blood,
            adapter: Box::new(halyard_eco_blood::BloodAdapter::new()),
        },
    ]
}

/// The registered adapters in fixed dispatch order (§6.1), as trait
/// objects. The effectful shells (M3.6 `apply` in `halyard-edit` /
/// `halyard-cli`) route manifest edits through them without depending on
/// the eco crates directly (§7.2 layering: the adapter trait lives in
/// core, the implementations here).
pub fn registered_adapters() -> Vec<&'static dyn EcosystemAdapter> {
    static CARGO: halyard_eco_cargo::CargoAdapter = halyard_eco_cargo::CargoAdapter;
    static NPM: halyard_eco_npm::NpmAdapter = halyard_eco_npm::NpmAdapter;
    static PYPI: halyard_eco_pypi::PyPiAdapter = halyard_eco_pypi::PyPiAdapter;
    static GO: halyard_eco_gomod::GoModAdapter = halyard_eco_gomod::GoModAdapter;
    static MAVEN: halyard_eco_maven::MavenAdapter = halyard_eco_maven::MavenAdapter;
    static NUGET: halyard_eco_nuget::NuGetAdapter = halyard_eco_nuget::NuGetAdapter;
    static DART: halyard_eco_dart::DartAdapter = halyard_eco_dart::DartAdapter;
    static RUBYGEMS: halyard_eco_rubygems::RubyGemsAdapter = halyard_eco_rubygems::RubyGemsAdapter;
    static DOCKER: halyard_eco_docker::DockerAdapter = halyard_eco_docker::DockerAdapter;
    static BLOOD: halyard_eco_blood::BloodAdapter = halyard_eco_blood::BloodAdapter;
    vec![
        &CARGO, &NPM, &PYPI, &GO, &MAVEN, &NUGET, &DART, &RUBYGEMS, &DOCKER, &BLOOD,
    ]
}

/// The pure orchestrator (§6.1 step 3): merge adapters' rows into a
/// workspace, build the graph, detect polyglot links.
///
/// # Errors
///
/// [`DiscoverError`] for duplicate package names (`E-DISC-DUPLICATE`),
/// unknown `[[link]]` names (`E-DISC-LINK-UNKNOWN`), and everything the
/// adapters surface (`E-DISC-*`).
pub fn discover_from_ctx(
    ctx: &DiscoverCtx,
    input: &DiscoverInput,
) -> Result<Discovery, DiscoverError> {
    let mut workspace = Workspace::new();
    let mut warnings: Vec<DiscoveryWarning> = Vec::new();
    let mut raw_rows: Vec<(Ecosystem, Vec<RawPackage>)> = Vec::new();

    for entry in adapters() {
        let rows = entry.adapter.discover(ctx)?;
        raw_rows.push((entry.ecosystem, rows));
    }

    // M8 (ADR-0062): the config-declared `generic` packages ride the
    // same orchestrator — the adapter is constructed per-run from the
    // `DiscoverInput` specs (discovery is config-driven, not
    // tree-scanned) and joins after the fixed adapters (§6.1 merge
    // order).
    if !input.generic.is_empty() {
        let generic = halyard_eco_generic::GenericAdapter::new(&input.generic);
        raw_rows.push((Ecosystem::Generic, generic.discover(ctx)?));
    }

    // Register packages in adapter order, checking duplicates per
    // ecosystem (§6.3 — cargo forbids duplicates, npm names are scoped).
    let mut seen: std::collections::BTreeMap<(String, String), String> =
        std::collections::BTreeMap::new();
    for (ecosystem, rows) in &raw_rows {
        for row in rows {
            let label = ecosystem_label(workspace.interner(), *ecosystem);
            let key = (label.to_owned(), row.name.clone());
            if let Some(first) = seen.get(&key) {
                return Err(DiscoverError::Duplicate {
                    name: row.name.clone(),
                    first: first.clone(),
                    second: row.manifest.clone(),
                });
            }
            seen.insert(key, row.manifest.clone());
            register_package(&mut workspace, *ecosystem, row)?;
            for warning in &row.warnings {
                warnings.push(warning.clone());
            }
        }
    }

    // One default independent group per workspace (§5.4); finer grouping
    // (fixed/linked) is planner/config policy from M1.9 on.
    let group_name = workspace.intern("default");
    let members: Vec<PkgId> = workspace.packages().iter().map(|p| p.id).collect();
    workspace.add_group(
        group_name,
        GroupPolicy::Independent,
        members,
        TagTemplate::independent_default(),
    );
    // M8 (ADR-0064): Blood releases the whole repository at one
    // `v{version}` tag, so its packages form a fixed group: every member
    // shares the strongest bump and one shared version/tag per release.
    let blood_members: Vec<PkgId> = workspace
        .packages()
        .iter()
        .filter(|pkg| pkg.ecosystem == Ecosystem::Blood)
        .map(|pkg| pkg.id)
        .collect();
    if !blood_members.is_empty() {
        let blood_name = workspace.intern("blood");
        let tag_template = halyard_eco_blood::tag::template();
        let gid = workspace.add_group(
            blood_name,
            GroupPolicy::Fixed,
            blood_members.clone(),
            tag_template,
        );
        for id in blood_members {
            if let Some(pkg) = workspace.package_mut(id) {
                pkg.group = gid;
            }
        }
    }
    // Resolve proven-internal dependency rows to edges (§5.3: out edges
    // to workspace members only). Both lookups ride name indexes built
    // once over the registered packages: the scale half of M10 (10k
    // packages) cannot afford a linear scan per row or per dependency.
    let mut by_name: std::collections::BTreeMap<String, PkgId> = std::collections::BTreeMap::new();
    let mut by_ecosystem_name: std::collections::BTreeMap<(String, String), PkgId> =
        std::collections::BTreeMap::new();
    for pkg in workspace.packages() {
        let Some(name) = workspace.interner().get(pkg.name) else {
            continue;
        };
        by_name.entry(name.to_owned()).or_insert(pkg.id);
        let label = ecosystem_label(workspace.interner(), pkg.ecosystem).to_owned();
        by_ecosystem_name
            .entry((label, name.to_owned()))
            .or_insert(pkg.id);
    }
    for (ecosystem, rows) in &raw_rows {
        for row in rows {
            let Some(pkg) = by_name.get(&row.name).copied() else {
                continue;
            };
            let mut edges: Vec<DepEdge> = Vec::new();
            for dep in &row.deps {
                if let Some(edge) = resolve_dep(&workspace, &by_ecosystem_name, *ecosystem, dep) {
                    edges.push(edge);
                }
            }
            if let Some(pkg_mut) = workspace.package_mut(pkg) {
                pkg_mut.deps = edges;
            }
        }
    }

    // Graph view (CSR + topo + SCC, §6.6). Cycle *detection* stays
    // available through `graph.topo_order()` (E-GRAPH-CYCLE with the
    // printed path); discovery itself stays total so `halyard graph`
    // (M1.10) can print the cycle.
    let graph = WorkspaceGraph::build(&workspace);

    // Polyglot links (§6.5) — recorded on the workspace.
    let links = detect_links(&workspace, &input.links)?;
    for link in links {
        workspace.push_link(link);
    }

    Ok(Discovery {
        workspace,
        graph,
        warnings,
    })
}

/// Stable ecosystem label for duplicate detection ("cargo"/"npm"/custom).
fn ecosystem_label(interner: &halyard_core::Interner, ecosystem: Ecosystem) -> &str {
    ecosystem.resolve(interner)
}

/// Converts one [`RawPackage`] into a registered [`Package`].
fn register_package(
    workspace: &mut Workspace,
    ecosystem: Ecosystem,
    row: &RawPackage,
) -> Result<PkgId, DiscoverError> {
    let manifest_error = |file: &str, message: String| DiscoverError::Manifest {
        file: file.to_owned(),
        format: ManifestFormat::Toml,
        message,
        span: None,
    };
    let root = RelPath::new(&row.root).ok_or_else(|| {
        manifest_error(
            &row.manifest,
            "package root is not a normalized path".to_owned(),
        )
    })?;
    let manifest = RelPath::new(&row.manifest).ok_or_else(|| {
        manifest_error(&row.manifest, "manifest path is not normalized".to_owned())
    })?;
    let version_source = match &row.version_source {
        RawVersionSource::Local => VersionSource::Local,
        RawVersionSource::WorkspaceInherited { file, key_path } => {
            VersionSource::WorkspaceInherited {
                file: RelPath::new(file).ok_or_else(|| {
                    manifest_error(
                        file,
                        "inherited-version manifest path is not normalized".to_owned(),
                    )
                })?,
                key_path: halyard_core::BString::from(key_path.as_str()),
            }
        }
        RawVersionSource::Dynamic => VersionSource::Dynamic,
        RawVersionSource::Tag => VersionSource::Tag,
    };
    let name_sym = workspace.intern(&row.name);
    let pkg = Package {
        id: PkgId::FIRST,
        name: name_sym,
        ecosystem,
        root,
        manifest,
        version: row.version.clone(),
        version_source,
        publishable: row.publishable,
        deps: Vec::new(),
        tag_template: row
            .tag_template
            .clone()
            .unwrap_or_else(TagTemplate::independent_default),
        changelog: row.changelog.as_ref().and_then(|c| RelPath::new(c)),
        version_site: row.version_site.clone(),
        include: PathFilter::new(Vec::new(), Vec::new()),
        group: GroupId::new(0),
        facets: row.facets,
    };
    Ok(workspace.push_package(pkg))
}

/// Resolves one raw dependency: proven-internal rows match a same-
/// ecosystem member by name; everything else is registry-resolved by the
/// package manager and stays external (this is what makes the cargo
/// differential exact).
fn resolve_dep(
    workspace: &Workspace,
    by_ecosystem_name: &std::collections::BTreeMap<(String, String), PkgId>,
    ecosystem: Ecosystem,
    dep: &RawDep,
) -> Option<DepEdge> {
    if !dep.internal {
        return None;
    }
    let label = ecosystem_label(workspace.interner(), ecosystem);
    let target = by_ecosystem_name
        .get(&(label.to_owned(), dep.name.clone()))
        .copied()?;
    Some(DepEdge {
        to: target,
        kind: dep.kind,
        req: dep.req.clone(),
        site: dep.site.clone(),
        raw: dep.raw.clone(),
    })
}

/// Repo-root-relative discovery entry point (§6.1 steps 1–2): walk +
/// read + [`discover_from_ctx`].
///
/// The repository root is `root` itself; when it carries no `.git`, the
/// walk still works (git-less checkouts are valid for discovery) — the
/// `gix::discover` refinement lands with the git engine (M2). The
/// config-declared `[[generic]]` version files (M8 ADR-0062) join the
/// manifest walk: the walk cannot know them by shape, so the input's
/// specs name the files to read.
pub fn discover_repo(root: &Path, input: &DiscoverInput) -> Result<Discovery, DiscoverError> {
    let ctx = collect_ctx(root, &input.generic)?;
    discover_from_ctx(&ctx, input)
}

/// The docker adapter's manifest-name grammar (the documented default
/// `Dockerfile` plus the `-f`-named variants `Dockerfile.<suffix>` and
/// `<stem>.dockerfile`).
fn is_docker_manifest(path: &str) -> bool {
    let name = path.rsplit('/').next().unwrap_or(path);
    if name == "Dockerfile" {
        return true;
    }
    if let Some(suffix) = name.strip_prefix("Dockerfile.") {
        return !suffix.is_empty();
    }
    name.rsplit_once('.').is_some_and(|(stem, extension)| {
        !stem.is_empty() && extension.eq_ignore_ascii_case("dockerfile")
    })
}

/// Walks `root` and reads every manifest-shaped file — plus the
/// config-declared `[[generic]]` version files — into a
/// [`DiscoverCtx`].
/// True when the repo-relative path (forward slashes) is one of the
/// manifest-shaped files discovery reads — the single predicate the walk
/// and the sparse-checkout check share, so "a committed package manifest
/// is hidden from the checkout" means exactly what the walk would have
/// read.
pub fn is_manifest_path(rel: &str) -> bool {
    let lower = rel.to_ascii_lowercase();
    rel == "Cargo.toml"
        || rel == "package.json"
        || rel == "pnpm-workspace.yaml"
        || rel == "pyproject.toml"
        || rel == "go.mod"
        || rel == "go.work"
        || rel == "pom.xml"
        || rel == "pubspec.yaml"
        || rel.ends_with("/Cargo.toml")
        || rel.ends_with("/package.json")
        || rel.ends_with("/pyproject.toml")
        || rel.ends_with("/go.mod")
        || rel.ends_with("/pom.xml")
        || rel.ends_with("/pubspec.yaml")
        // M8 (ADR-0058 continued): the maven adapter's Gradle half
        // owns the `build.gradle` / `build.gradle.kts` literal-
        // assignment grammar — the documented build-file names join
        // the walk (root and nested), and the sibling
        // `settings.gradle` / `settings.gradle.kts` governance files
        // join it too (the multi-project aggregator shape; a
        // settings file is never a package manifest — it carries no
        // version slot — but discovery reads its `rootProject.name`
        // / `include` grammar for the governed names). `buildSrc`
        // and `init.gradle` stay out of the subset.
        || ((rel == "build.gradle"
            || rel == "build.gradle.kts"
            || rel.ends_with("/build.gradle")
            || rel.ends_with("/build.gradle.kts"))
            && !rel.split('/').any(|component| component == "buildSrc"))
        || rel == "settings.gradle"
        || rel == "settings.gradle.kts"
        || rel.ends_with("/settings.gradle")
        || rel.ends_with("/settings.gradle.kts")
        // The Gradle project-property file: the `version` property
        // is the inherited version site of a build file with no
        // `version = …` assignment (root and nested).
        || rel == "gradle.properties"
        || rel.ends_with("/gradle.properties")
        // M8 (ADR-0059): the nuget adapter owns the SDK-style
        // project-file grammar — `.csproj`, `.vbproj` and `.fsproj`
        // all join the walk.
        || lower.ends_with(".csproj")
        || lower.ends_with(".vbproj")
        || lower.ends_with(".fsproj")
        // M8 (ADR-0061): the rubygems adapter owns the `.gemspec`
        // grammar — every gemspec file joins the walk, and so do the
        // external version carriers its dynamic-version resolution
        // reads (`lib/.../version.rb`, the gem-root `VERSION`).
        || rel.ends_with(".gemspec")
        || rel == "version.rb"
        || rel.ends_with("/version.rb")
        || rel == "VERSION"
        || rel.ends_with("/VERSION")
        // M8 (ADR-0063): the docker adapter owns the Docker
        // manifest grammar — the documented default build input and
        // its suffixed variants (`Dockerfile.<suffix>`,
        // `<stem>.Dockerfile`) join the walk.
        || is_docker_manifest(rel)
        // M8 (ADR-0064): the blood adapter owns the package.blood /
        // workspace.blood block-literal grammar — every manifest
        // joins the walk (root and nested).
        || rel == "package.blood"
        || rel.ends_with("/package.blood")
        || rel == "workspace.blood"
        || rel.ends_with("/workspace.blood")
        // CPM slice 6: the nuget adapter's central package
        // management files — every `Directory.Packages.props` joins
        // the walk (root and nested, the NuGet scope rule).
        || rel == "Directory.Packages.props"
        || rel.ends_with("/Directory.Packages.props")
        // The shared MSBuild defaults file: the nearest
        // `Directory.Build.props` supplies a project's inherited
        // pack version (root and nested).
        || rel == "Directory.Build.props"
        || rel.ends_with("/Directory.Build.props")
}

/// Walks `root` and reads every manifest-shaped file ([`is_manifest_path`])
/// — plus the config-declared `[[generic]]` version files — into a
/// [`DiscoverCtx`].
pub fn collect_ctx(
    root: &Path,
    generic_specs: &[GenericFileSpec],
) -> Result<DiscoverCtx, DiscoverError> {
    let mut ctx = DiscoverCtx::new();
    // The declared version files join the inventory first (the adapter
    // refuses a declared-but-missing file; a non-normalized path would
    // be ignored by `insert_file`, so the loader's validation is the
    // authority — belt and braces, both refuse).
    for spec in generic_specs {
        let path = root.join(&spec.file);
        let bytes = std::fs::read(&path).map_err(|e| DiscoverError::Io {
            path: spec.file.clone(),
            message: e.to_string(),
        })?;
        ctx.insert_file(&spec.file, bytes);
    }
    let walker = ignore::WalkBuilder::new(root)
        .hidden(true)
        .filter_entry(|entry| {
            // Belt and braces: prune build dirs even without .gitignore.
            if entry.depth() == 0 {
                return true;
            }
            !matches!(
                entry.file_name().to_str(),
                Some(".git" | "target" | "node_modules")
            )
        })
        .build();
    // Walk first, read after: the reads are independent per file, so a
    // large workspace reads them in parallel (scoped threads, §14.2
    // "parallelism only when N > threshold"); the result order is the
    // walk order, so errors stay deterministic.
    let mut manifests: Vec<(String, std::path::PathBuf)> = Vec::new();
    for entry in walker {
        let entry = entry.map_err(|e| DiscoverError::Io {
            path: root.display().to_string(),
            message: e.to_string(),
        })?;
        let path = entry.path();
        // The walk entry already carries the readdir file type on every
        // supported filesystem; fall back to a stat only when it does
        // not. At 10k packages the saved stats are the difference
        // between one syscall and two per walked entry (M10 scale).
        let is_file = match entry.file_type() {
            // A symlink entry carries the link's own type; the old
            // `path.is_file()` followed it, so fall back to the stat for
            // symlinks only (a linked manifest is still a manifest).
            Some(file_type) if file_type.is_symlink() => path.is_file(),
            Some(file_type) => file_type.is_file(),
            None => path.is_file(),
        };
        if !is_file {
            continue;
        }
        let Some(rel) = path.strip_prefix(root).ok().and_then(|r| r.to_str()) else {
            continue;
        };
        let rel = rel.replace('\\', "/");
        if !is_manifest_path(&rel) {
            continue;
        }
        manifests.push((rel, path.to_path_buf()));
    }
    let bytes = read_manifests(&manifests)?;
    for ((rel, _), bytes) in manifests.into_iter().zip(bytes) {
        ctx.insert_file(&rel, bytes);
    }
    Ok(ctx)
}

/// Below this many manifest files the reads stay sequential (the thread
/// spawn is not worth it for small workspaces).
const PARALLEL_READ_THRESHOLD: usize = 128;

/// Upper bound on reader threads: the walk is I/O-bound and the host is
/// shared (§14.2 — parallelism only when N > threshold).
const MAX_READ_THREADS: usize = 8;

/// Reads every manifest file in order; large workspaces fan the reads
/// out over scoped threads and reassemble the results in the original
/// order (deterministic errors: the first failing path in walk order).
fn read_manifests(
    manifests: &[(String, std::path::PathBuf)],
) -> Result<Vec<Vec<u8>>, DiscoverError> {
    let sequential =
        |files: &[(String, std::path::PathBuf)]| -> Vec<Result<Vec<u8>, DiscoverError>> {
            files
                .iter()
                .map(|(rel, path)| {
                    std::fs::read(path).map_err(|e| DiscoverError::Io {
                        path: rel.clone(),
                        message: e.to_string(),
                    })
                })
                .collect()
        };
    let count = manifests.len();
    let threads = std::thread::available_parallelism()
        .map_or(1, std::num::NonZeroUsize::get)
        .min(MAX_READ_THREADS)
        .min(count);
    if count < PARALLEL_READ_THRESHOLD || threads <= 1 {
        return sequential(manifests).into_iter().collect();
    }
    let chunk = count.div_ceil(threads);
    let mut results: Vec<Result<Vec<u8>, DiscoverError>> = Vec::with_capacity(count);
    let mut worker_failed = false;
    std::thread::scope(|scope| {
        let handles: Vec<_> = manifests
            .chunks(chunk)
            .map(|chunk_files| scope.spawn(|| sequential(chunk_files)))
            .collect();
        for handle in handles {
            match handle.join() {
                Ok(chunk_results) => results.extend(chunk_results),
                Err(_) => worker_failed = true,
            }
        }
    });
    if worker_failed {
        return Err(DiscoverError::Io {
            path: manifests
                .first()
                .map_or_else(String::new, |(rel, _)| rel.clone()),
            message: "a manifest read worker thread panicked".to_owned(),
        });
    }
    results.into_iter().collect()
}
