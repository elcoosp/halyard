//! [`EcosystemAdapter`] implementation for the `Docker image tags`
//! ecosystem (M8, the §17 `Docker image tags` cell — the next listed
//! cell after `generic` (ADR-0062), ADR-0063).
//!
//! A docker package is an image manifest: every `Dockerfile` in the
//! committed tree is a standalone package row (the image is the
//! package; the manifest is the Dockerfile — the `RubyGems` cell's
//! per-file shape, ADR-0061). The version is the OCI-documented version
//! annotation (`org.opencontainers.image.version` — *"version of the
//! packaged software"*, *"version MAY be Semantic
//! versioning-compatible"*) carried by the Dockerfile reference's
//! `LABEL` instruction (*"The LABEL instruction adds metadata to an
//! image. A LABEL is a key-value pair."* — the VERIFIED grammar lives
//! in `docs/research/docker-image-tags.md`). A `FROM` row *"sets the
//! base image"* — its tag is the base image's version, never this
//! package's, so it is consumed unmodeled and never an edit site.
//! Docker's own override rule (*"the most-recently-applied value
//! overrides any previously-set value"*) makes the LAST version label
//! the row's site; superseded rows warn.
//!
//! The label value follows the ADR-0056 fail-closed discipline: only
//! semver-parseable values are canonical; every other spelling is
//! recognized-but-non-canonical — **warned, unpublishable, no edit
//! site, never rewritten**.
//!
//! Docker publishing carries no argv arm yet — building and pushing an
//! image spawns the local daemon, a contract no argv grammar exists for
//! — so rows carry `publishable = false` (the engine's disabled shape;
//! ADR-0063 D5); the planner's registry arm names the documented
//! default registry host (`docker.io`: an unqualified `docker pull
//! debian` resolves to `docker.io/library/debian:latest`).
//!
//! There is no dependency grammar: a `FROM`/`COPY` row names base
//! images and build stages, not workspace members — a docker package
//! declares no outgoing edges (cross-package cascade rides the explicit
//! `[[link]]` config surface).

use halyard_core::EcosystemAdapter;
use halyard_core::discover::{
    DiscoverCtx, DiscoverError, DiscoveryWarning, ManifestFormat, RawPackage, RawVersionSource,
};
use halyard_core::package::{Ecosystem, ManifestSite, RelPath};
use semver::Version;

pub mod edit;
pub mod grammar;
pub mod publish;

/// The OCI annotations key the version rides (the Image Spec's
/// annotations table: *"version of the packaged software"*).
pub const VERSION_LABEL: &str = "org.opencontainers.image.version";
/// The OCI annotations key the identity chain's head rides
/// (*"Human-readable title of the image"*).
pub const TITLE_LABEL: &str = "org.opencontainers.image.title";

/// The docker-family adapter (§7.3 discovery + manifest-edit subset).
#[derive(Clone, Copy, Debug, Default)]
pub struct DockerAdapter;

impl DockerAdapter {
    /// New adapter.
    pub fn new() -> Self {
        Self
    }
}

/// The release version the `Dockerfile` **bytes** carry — the
/// semver-canonical pairing text when the last `org.opencontainers.image.version`
/// label's value is a canonical spelling, `None` otherwise (non-semver
/// spellings never pair; the documented HEAD fallback governs). The
/// probe input the tag-target pinpoint walk consumes for the docker
/// ecosystem (see `halyard_git::tag_target::ManifestVersionProbe`; the
/// git engine never parses manifests itself).
#[must_use]
pub fn manifest_version(bytes: &[u8]) -> Option<String> {
    let text = std::str::from_utf8(bytes).ok()?;
    let file = grammar::parse_dockerfile(text).ok()?;
    let value = version_value(&file.labels)?.value.clone();
    Version::parse(&value).ok().map(|_| value)
}

impl EcosystemAdapter for DockerAdapter {
    fn id(&self) -> &'static str {
        "docker"
    }

    fn discover(&self, ctx: &DiscoverCtx) -> Result<Vec<RawPackage>, DiscoverError> {
        // Every Docker manifest in the committed tree (sorted walk
        // order, I3) is a candidate manifest: the documented default
        // build input (`docker build PATH` reads `PATH/Dockerfile`) and
        // its conventional suffixed variants (`Dockerfile.<suffix>`,
        // `<stem>.Dockerfile`) — the `-f`-named inputs.
        let manifests: Vec<String> = ctx
            .tree()
            .filter(|path| is_manifest_path(path))
            .map(std::borrow::ToOwned::to_owned)
            .collect();
        let mut packages = Vec::new();
        for path in &manifests {
            let Some(bytes) = ctx.file(path) else {
                continue;
            };
            let text = std::str::from_utf8(bytes).map_err(|_| DiscoverError::Manifest {
                file: path.clone(),
                format: ManifestFormat::Dockerfile,
                message: "manifest is not valid UTF-8".to_owned(),
                span: None,
            })?;
            let file =
                grammar::parse_dockerfile(text).map_err(|error| DiscoverError::Manifest {
                    file: path.clone(),
                    format: ManifestFormat::Dockerfile,
                    message: error.to_string(),
                    span: None,
                })?;
            packages.push(row(path, &file)?);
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

/// True when the path's last segment names a Docker manifest: the
/// literal `Dockerfile`, `Dockerfile.<suffix>` (a non-empty suffix),
/// or `<stem>.dockerfile` (the extension compared ASCII-case-
/// insensitively, a non-empty stem). A non-empty suffix after
/// `Dockerfile.` is the variant's discriminator (the `-f` named input);
/// a bare `.dockerfile` or a name with no dot boundary is not a
/// manifest.
#[must_use]
pub fn is_manifest_path(path: &str) -> bool {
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

/// The variant discriminator a manifest file name carries: the suffix
/// for `Dockerfile.<suffix>`, the stem for `<stem>.Dockerfile`, and
/// `None` for the literal `Dockerfile`.
fn variant_discriminator(path: &str) -> Option<&str> {
    let name = path.rsplit('/').next().unwrap_or(path);
    if name == "Dockerfile" {
        return None;
    }
    if let Some(suffix) = name.strip_prefix("Dockerfile.") {
        return (!suffix.is_empty()).then_some(suffix);
    }
    name.rsplit_once('.')
        .filter(|(stem, extension)| {
            !stem.is_empty() && extension.eq_ignore_ascii_case("dockerfile")
        })
        .map(|(stem, _)| stem)
}

/// The repo-relative directory of a Dockerfile path
/// (`Dockerfile` → the root, `services/api/Dockerfile` →
/// `services/api`).
fn dir_of(manifest_path: &str) -> String {
    manifest_path
        .rsplit_once('/')
        .map_or(String::new(), |(dir, _)| dir.to_owned())
}

/// The repo-relative directory's own name (`services/api` → `api`, the
/// root → `None`).
fn context_name(dir: &str) -> Option<&str> {
    dir.rsplit('/').next().filter(|name| !name.is_empty())
}

/// The LAST version-label pair (Docker's documented override rule: *"If
/// a label already exists but with a different value, the
/// most-recently-applied value overrides any previously-set value"*) —
/// `None` when the manifest carries no version label.
fn version_value(labels: &[grammar::LabelPair]) -> Option<&grammar::LabelPair> {
    labels.iter().rev().find(|pair| pair.key == VERSION_LABEL)
}

/// The stage-reachability rule: a label carried by a stage the final
/// image is not based on never lands in the built image — the adapter
/// warns and drops it from the version search.
fn warn_unreachable(file: &grammar::Dockerfile, name: &str, warnings: &mut Vec<DiscoveryWarning>) {
    for pair in &file.unreachable_labels {
        warnings.push(DiscoveryWarning {
            code: "unreachable-stage-label",
            subject: name.to_owned(),
            message: format!(
                "the label {}={:?} rides a build stage the final image is not based on \
                 (labels from intermediate stages are only present in the final image if \
                 the final stage is directly or indirectly based on them) — ignored",
                pair.key, pair.value
            ),
        });
    }
}

/// Builds one raw package row from a parsed Dockerfile (§6.1 merge
/// row).
fn row(manifest_path: &str, file: &grammar::Dockerfile) -> Result<RawPackage, DiscoverError> {
    let manifest = RelPath::new(manifest_path).ok_or_else(|| DiscoverError::Manifest {
        file: manifest_path.to_owned(),
        format: ManifestFormat::Dockerfile,
        message: "manifest path is not a normalized repo-relative path".to_owned(),
        span: None,
    })?;
    let mut warnings: Vec<DiscoveryWarning> = Vec::new();
    // The identity chain (ADR-0063 D2): the OCI title label → the
    // containing directory's name (the documented build context) → the
    // manifest path. A suffixed variant qualifies the directory name
    // with its discriminator (`Dockerfile.dev` in `api/` → `api.dev`,
    // `web.Dockerfile` in `api/` → `api.web`) so two manifests in one
    // directory never collide; a root variant has no directory to
    // qualify and keeps its manifest path. A collision is the
    // orchestrator's per-ecosystem duplicate refusal
    // (`E-DISC-DUPLICATE`).
    let title = file
        .labels
        .iter()
        .find(|pair| pair.key == TITLE_LABEL)
        .map(|pair| pair.value.clone());
    let dir = dir_of(manifest_path);
    let derived = match (context_name(&dir), variant_discriminator(manifest_path)) {
        (Some(context), Some(variant)) => format!("{context}.{variant}"),
        (Some(context), None) => context.to_owned(),
        (None, _) => manifest_path.to_owned(),
    };
    let name = title.unwrap_or(derived);
    // The version row: the LAST version label is the site; superseded
    // rows warn (the override rule is Docker's own semantics — modeled,
    // not guessed).
    let version_pairs = file
        .labels
        .iter()
        .filter(|pair| pair.key == VERSION_LABEL)
        .collect::<Vec<_>>();
    // Every row before the last is superseded (the override rule is
    // Docker's own semantics — modeled, not guessed): one warning per
    // superseded row, the last row stays the edit site. (The prior
    // `!mid.is_empty()` guard suppressed the warning for exactly the
    // two-label case the contract pins — the middle binding of
    // `[first, mid @ .., last]` is empty there.)
    if let Some((_last, earlier)) = version_pairs.split_last() {
        for row in earlier {
            warnings.push(DiscoveryWarning {
                code: "superseded-version-label",
                subject: name.clone(),
                message: format!(
                    "an earlier {VERSION_LABEL} row carrying {:?} is superseded; the \
                     most-recently-applied value overrides any previously-set value (the \
                     documented LABEL override rule) — the last row is the edit site",
                    row.value
                ),
            });
        }
    }
    warn_unreachable(file, &name, &mut warnings);
    let last = version_value(&file.labels);
    let (version, site) = if let Some(pair) = last
        && let Ok(value) = Version::parse(&pair.value)
    {
        (
            Some(value),
            Some(ManifestSite {
                file: manifest.clone(),
                spans: vec![pair.arg_site.unwrap_or(pair.span)],
            }),
        )
    } else if let Some(pair) = last {
        warnings.push(DiscoveryWarning {
            code: "non-canonical-version",
            subject: name.clone(),
            message: format!(
                "the version label {:?} is a spelling the plan contract cannot render \
                 (semver is the plan contract's type); package treated as \
                 unpublishable and never rewritten",
                pair.value
            ),
        });
        (None, None)
    } else {
        warnings.push(DiscoveryWarning {
            code: "no-version",
            subject: name.clone(),
            message: format!(
                "no {VERSION_LABEL} label row; no version is discoverable, the package \
                 is treated as unpublished"
            ),
        });
        (None, None)
    };
    // ADR-0063 continued: the `docker build` / `docker push` argv arm
    // exists, so a row whose identity names a valid Docker repository
    // and whose canonical version is a valid Docker tag is publishable;
    // an image name outside the repository grammar (for example an
    // uppercase OCI title) stays unpublishable — the probe never sends
    // an invalid name.
    let publishable = publish::is_docker_repository_name(&name)
        && version
            .as_ref()
            .is_some_and(|v| publish::is_docker_tag(&v.to_string()));
    Ok(RawPackage {
        name,
        ecosystem: Ecosystem::Docker,
        root: dir_of(manifest_path),
        manifest: manifest_path.to_owned(),
        version,
        version_source: RawVersionSource::Local,
        publishable,
        deps: Vec::new(),
        tag_template: None,
        changelog: None,
        version_site: site,
        include: halyard_core::package::PathFilter::new(Vec::new(), Vec::new()),
        facets: halyard_core::Facets::default(),
        warnings,
    })
}
