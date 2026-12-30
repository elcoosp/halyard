//! Package, dependency-edge and workspace types (§5.3, §6.6), plus the tag
//! template grammar (appendix A.3).
//!
//! This module is the discovery output contract: adapters (M1.5/M1.6)
//! produce a [`Workspace`]; the graph enrichment (CSR adjacency, topo
//! order, SCCs, polyglot links) is layered on by M1.7.

use bstr::BString;
use semver::Version;

use crate::id::{Interner, PkgId, Sym};

/// Package ecosystem (§5.2). Open set: built-ins plus adapter-registered
/// `Custom` symbols. `#[non_exhaustive]`: new built-ins require an ADR.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Ecosystem {
    /// Rust / crates.io (`Cargo.toml`).
    Cargo,
    /// npm / pnpm / yarn / bun (`package.json` family, §6.4).
    Npm,
    /// Python / `PyPI` (`pyproject.toml` PEP 621 manifests, uv workspaces,
    /// M8 step 1 — ADR-0056).
    PyPi,
    /// Go (`go.mod` modules, `go.work` workspaces, M8 — ADR-0057): the
    /// tag-only ecosystem — the `go.mod` grammar carries no version field
    /// for the module itself, versions are the repository's semantic
    /// version tags, and there is no registry publish step.
    Go,
    /// Maven (`pom.xml` and Gradle `build.gradle`/`build.gradle.kts`
    /// manifests, M8 — ADR-0058 and ADR-0058 continued): the Maven/Gradle
    /// cell — the pom.xml half plus the Gradle literal-assignment half.
    /// Versions are manifest rows under Maven's own `ComparableVersion`
    /// grammar (the pom half) or the documented Gradle `version = '…'` /
    /// `version = "…"` literal assignment (the Gradle half, the Project
    /// API's writable `Object` property) — the adapter plans only the
    /// semver-parseable spellings (ADR-0056's fail-closed discipline;
    /// Maven qualifier forms like `1.2.3-SNAPSHOT` parse as semver, and
    /// a Gradle double-quoted template carrying `$` is non-literal), and
    /// Maven Central publishing carries no argv grammar yet (the row
    /// publishes as the engine's disabled shape).
    Maven,
    /// `NuGet` (SDK-style `.csproj` manifests, M8 — ADR-0059): versions
    /// are the pack target's `PackageVersion`/`Version` property rows
    /// (the documented `PackageVersion` → `$(Version)` resolution; only
    /// semver-parseable spellings are canonical per ADR-0056's
    /// discipline), and `dotnet` publishing carries no argv grammar yet
    /// (the row publishes as the engine's disabled shape).
    Nuget,
    /// Dart/pub (`pubspec.yaml` manifests, M8 — ADR-0060): versions are
    /// the pubspec's own `version` rows (the documented three-number
    /// semver grammar; only semver-parseable spellings are canonical per
    /// ADR-0056's discipline), and pub.dev publishing documents no token
    /// env var — the row publishes as the engine's disabled shape until
    /// a pub.dev auth grammar exists.
    Dart,
    /// The `RubyGems` ecosystem (`*.gemspec` manifests, M8 — ADR-0061):
    /// versions are the gemspec's `version` attribute rows at the
    /// `Gem::Version` grammar (*"Versions shall be represented by three
    /// non-negative integers, separated by periods (e.g. 3.1.4)."*; only
    /// semver-parseable spellings are canonical per ADR-0056's
    /// discipline), and `RubyGems` publishing carries no argv arm yet (the
    /// documented flow pushes a built `.gem` whose credential surface is
    /// the local `~/.gem/credentials` file) — the row publishes as the
    /// engine's disabled shape.
    RubyGems,
    /// The `generic` ecosystem (config-declared packages over
    /// regex-edited version files, M8 — ADR-0062): the escape hatch for
    /// repositories no manifest grammar covers. The version is the named
    /// `version` capture group of the user-declared pattern in the
    /// declared file (only semver-parseable captures are canonical per
    /// ADR-0056's discipline), and the release carries **no publish
    /// decision** — the plan names no registry for the generic
    /// ecosystem, and inventing one is precisely what the escape hatch
    /// must not do (the tag is the artifact; the user's own pipeline
    /// owns publishing).
    Generic,
    /// The `Docker image tags` ecosystem (`Dockerfile` manifests, M8 —
    /// ADR-0063): versions are the OCI-documented version annotation
    /// (`org.opencontainers.image.version`, *"version of the packaged
    /// software"*) carried by the Dockerfile reference's `LABEL`
    /// instruction (only semver-parseable values are canonical per
    /// ADR-0056's discipline), a `FROM` row's tag is the **base**
    /// image's version and never an edit site, and `docker` publishing
    /// carries no argv grammar yet (the row publishes as the engine's
    /// disabled shape).
    Docker,
    /// The Blood language ecosystem (`package.blood` manifests,
    /// `workspace.blood` workspaces, M8 — ADR-0064): the tag-only cell —
    /// Blood has no registry, the release artifact is the repository's
    /// `vX.Y.Z` tag, one tag covers every workspace member, and the
    /// manifest `version:` row is optional and not maintained (the tag
    /// is the version truth). Rows carry no publish decision.
    Blood,
    /// Adapter-defined ecosystem; the symbol resolves through the
    /// workspace [`Interner`].
    Custom(Sym),
}

impl Ecosystem {
    /// Stable identifier used in plans and tag templates: `cargo`,
    /// `npm`, `pypi`, `go`, `maven`, `nuget`, `dart`, `rubygems`,
    /// `generic`, `docker`, `blood`, or the interner-resolved custom name
    /// (`custom` for a foreign symbol).
    pub fn resolve<'a>(&self, interner: &'a Interner) -> &'a str {
        match self {
            Self::Cargo => "cargo",
            Self::Npm => "npm",
            Self::PyPi => "pypi",
            Self::Go => "go",
            Self::Maven => "maven",
            Self::Nuget => "nuget",
            Self::Dart => "dart",
            Self::RubyGems => "rubygems",
            Self::Generic => "generic",
            Self::Docker => "docker",
            Self::Blood => "blood",
            Self::Custom(sym) => interner.get(*sym).unwrap_or("custom"),
        }
    }

    /// Whether the ecosystem carries its version in the **release tag**
    /// rather than a manifest row (`go.mod` has no version field — the
    /// version is the repository's semver tag, M8 ADR-0057; Blood has no
    /// registry and one repository tag releases the workspace, M8
    /// ADR-0064). Tag-only packages plan from the release base tag
    /// (§8.2) instead of being skipped for a missing manifest version.
    pub fn is_tag_only(&self) -> bool {
        matches!(self, Self::Go | Self::Blood)
    }
}

/// The major version suffix of a module-style package name (M8
/// ADR-0057): the FINAL `/vN` path element with N ≥ 2, no leading zero
/// and no dots (`go.dev/ref/mod`: *"Starting with major version 2,
/// module paths must have a major version suffix like /v2 that matches
/// the major version"*; a final `/vN` where *"N must not begin with a
/// leading zero, must not be /v1, and must not contain any dots"*).
/// `None` for names without a suffix — v0/v1 paths carry none.
#[must_use]
pub fn major_version_suffix(name: &str) -> Option<u64> {
    // The suffix is a path element of a normalized module path: empty
    // components never occur in one.
    if name.is_empty() || name.split('/').any(str::is_empty) {
        return None;
    }
    let last = name.rsplit_once('/').map(|(_, last)| last)?;
    let digits = last.strip_prefix('v')?;
    if digits.is_empty() || digits.starts_with('0') || digits.contains('.') {
        return None;
    }
    let major: u64 = digits.parse().ok()?;
    (major >= 2).then_some(major)
}

/// Repo-relative, forward-slash, UTF-8 path (§5.3): no leading `/`, no
/// empty components, no `.`/`..` components, no backslashes. The **empty
/// string** is a valid [`RelPath`]: it names the repository root itself,
/// which discovery needs for root-level packages (§6.1 single-package
/// mode / root workspace members).
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct RelPath(String);

impl RelPath {
    /// Validates and constructs; `None` when `raw` is not a normalized
    /// repo-relative path. The empty string names the repository root and
    /// is valid (§6.1 root packages / single-package mode).
    pub fn new(raw: &str) -> Option<Self> {
        if raw.is_empty() {
            return Some(Self(raw.to_owned()));
        }
        if raw.starts_with('/') || raw.contains('\\') {
            return None;
        }
        let bad_component = raw
            .split('/')
            .any(|c| c.is_empty() || c == "." || c == "..");
        if bad_component {
            return None;
        }
        Some(Self(raw.to_owned()))
    }

    /// Path text (forward slashes).
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// Joins a validated relative suffix (invariant-preserving: both parts
    /// are already normalized). Joining onto the repo root yields the
    /// suffix unchanged.
    #[must_use]
    pub fn join(&self, suffix: &RelPath) -> RelPath {
        if self.0.is_empty() {
            return suffix.clone();
        }
        RelPath(format!("{}/{}", self.0, suffix.0))
    }

    /// Last path segment (`Cargo.toml` for `crates/core/Cargo.toml`).
    pub fn file_name(&self) -> &str {
        self.0.rsplit('/').next().unwrap_or_default()
    }

    /// Host path for filesystem effects (edits, reads).
    pub fn to_path_buf(&self) -> std::path::PathBuf {
        std::path::PathBuf::from(&self.0)
    }
}

impl std::fmt::Display for RelPath {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::fmt::Debug for RelPath {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // Deterministic rendering (snapshot output): the plain path text.
        f.write_str(&self.0)
    }
}

/// Where a package's version comes from (§5.3).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum VersionSource {
    /// Written in the package's own manifest.
    Local,
    /// Inherited from the workspace (`version.workspace = true`): edits go
    /// to the workspace manifest once and all inheritors form one lockstep
    /// unit (§6.3).
    WorkspaceInherited {
        /// Manifest carrying the authoritative version.
        file: RelPath,
        /// Key path inside that manifest (e.g. `package.version`).
        key_path: BString,
    },
    /// Generated by a tool; not editable in place.
    Dynamic,
    /// Carried by the repository's release tag itself; the manifest has
    /// no version row (`go.mod` modules, M8 ADR-0057 — the version comes
    /// from the release base tag per §8.2, and there is no editable site).
    Tag,
}

/// Dependency edge kind (§5.3). The derived order is the deterministic
/// tie-break for CSR neighbor sorting (graph module, M1.7).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum DepKind {
    /// `[dependencies]`.
    Normal,
    /// `[build-dependencies]`.
    Build,
    /// `[dev-dependencies]` (never forces cascades by default, §6.3).
    Dev,
    /// npm `peerDependencies`.
    Peer,
    /// An optional dependency (`optional = true` / `optionalDependencies`).
    Optional,
}

impl DepKind {
    /// Wire keyword used by `halyard-plan/v1` cascade reasons.
    pub const fn wire_key(self) -> &'static str {
        match self {
            Self::Normal => "normal",
            Self::Build => "build",
            Self::Dev => "dev",
            Self::Peer => "peer",
            Self::Optional => "optional",
        }
    }
}

/// npm `workspace:` protocol shape (§6.4).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum WorkspaceProtocol {
    /// `workspace:*`.
    Star,
    /// `workspace:^`.
    Caret,
    /// `workspace:~`.
    Tilde,
    /// `workspace:1.2.3` (explicit version).
    Exact,
}

/// A dependency requirement as written in a manifest (§5.3
/// `DepEdge.req`). The requirement's edit site is recorded separately in
/// [`ManifestSite`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ReqSpec {
    /// A semver requirement string (cargo-style ranges).
    VersionReq(semver::VersionReq),
    /// `workspace:*` / `workspace:^` / `workspace:~` / `workspace:1.2.3`.
    WorkspaceProtocol(WorkspaceProtocol),
    /// pnpm `catalog:` (default catalog) or `catalog:<name>` (§6.4).
    Catalog(Option<BString>),
    /// A path dependency with no version requirement.
    PathOnly,
    /// Ecosystem-specific requirement text that the semver grammar does
    /// not cover (ADR-0006): npm ranges like `>=8 <10` or `1.x`,
    /// `git:`/`http:` URLs. Carried verbatim so discovery never fails on
    /// a foreign grammar; the version rewriter treats it as
    /// unrewritable.
    Other {
        /// The raw requirement text.
        raw: BString,
    },
}

/// Byte range within a manifest file (§5.3 edit sites, §9.1 patches).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Span {
    /// Inclusive start byte offset.
    pub start: u32,
    /// Exclusive end byte offset.
    pub end: u32,
}

/// Where a requirement is written: one manifest file plus the byte span(s)
/// carrying the requirement text (the patch target, §9.1).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ManifestSite {
    /// Manifest carrying the requirement.
    pub file: RelPath,
    /// Byte spans of the requirement text (ordered, non-overlapping).
    pub spans: Vec<Span>,
}

/// include/exclude globs deciding which changed paths count towards a
/// package (§5.3, §8.4). Pattern *matching* lands with the tree-diff stage
/// (M2.3); this type is the shared data carrier for adapters and config.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PathFilter {
    include: Vec<BString>,
    exclude: Vec<BString>,
}

impl PathFilter {
    /// Builds a filter from include/exclude glob strings (empty include
    /// list = "everything counts" until the walk stage refines it).
    pub fn new(include: Vec<String>, exclude: Vec<String>) -> Self {
        Self {
            include: include.into_iter().map(BString::from).collect(),
            exclude: exclude.into_iter().map(BString::from).collect(),
        }
    }

    /// Include globs (empty = unrestricted).
    pub fn include(&self) -> &[BString] {
        &self.include
    }

    /// Exclude globs.
    pub fn exclude(&self) -> &[BString] {
        &self.exclude
    }

    /// True when both lists are empty.
    pub fn is_empty(&self) -> bool {
        self.include.is_empty() && self.exclude.is_empty()
    }
}

/// Errors from [`TagTemplate::parse`] (appendix A.3 grammar). Surfaced to
/// users as `E-CFG-TAG-STYLE` through the config loader (M1.8).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TagTemplateError {
    /// The template contains a nested `{` inside a placeholder.
    UnclosedBrace,
    /// A placeholder token is not one of the supported names.
    UnknownPlaceholder {
        /// The offending token (without braces).
        token: String,
    },
    /// The template carries no `{version}` placeholder, so no version can
    /// be extracted from rendered tags.
    MissingVersionPlaceholder,
    /// A placeholder token appears more than once.
    DuplicatePlaceholder {
        /// The duplicated token.
        token: String,
    },
    /// The template is empty.
    Empty,
}

impl std::fmt::Display for TagTemplateError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::UnclosedBrace => {
                write!(f, "template has a nested or unterminated `{{`")
            }
            Self::UnknownPlaceholder { token } => write!(
                f,
                "unknown placeholder `{{{token}}}` (supported: name, version, major, minor, \
                 patch, ecosystem)"
            ),
            Self::MissingVersionPlaceholder => {
                write!(f, "template must contain a `{{version}}` placeholder")
            }
            Self::DuplicatePlaceholder { token } => {
                write!(f, "placeholder `{{{token}}}` appears more than once")
            }
            Self::Empty => write!(f, "template is empty"),
        }
    }
}

impl std::error::Error for TagTemplateError {}

/// Tag naming template (appendix A.3): literal text plus the placeholders
/// `{name}`, `{version}`, `{major}`, `{minor}`, `{patch}`, `{ecosystem}`.
/// Defaults: `v{version}` for single-package mode, `{name}-v{version}` for
/// independent packages.
///
/// The literal `auto` style is resolved by the config layer (M1.8) before a
/// template is constructed; [`TagTemplate::parse`] rejects it via
/// [`TagTemplateError::MissingVersionPlaceholder`].
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct TagTemplate(String);

impl TagTemplate {
    /// Supported placeholder tokens.
    const SUPPORTED: &'static [&'static str] =
        &["name", "version", "major", "minor", "patch", "ecosystem"];

    /// The appendix-A.3 independent-package default: `{name}-v{version}`.
    pub const INDEPENDENT_DEFAULT: &str = "{name}-v{version}";

    /// The independent-package default template (`{name}-v{version}`).
    ///
    /// The literal bypasses [`TagTemplate::parse`]; that bypass is
    /// pinned by the `independent_default_is_a_valid_template` test,
    /// which parses [`TagTemplate::INDEPENDENT_DEFAULT`] and asserts
    /// equality — the guarantee lives in the test-pinned constant, not
    /// in a runtime `unreachable!` panic surface.
    #[must_use]
    pub fn independent_default() -> Self {
        Self(Self::INDEPENDENT_DEFAULT.to_owned())
    }

    /// Parses and validates a template string.
    pub fn parse(raw: &str) -> Result<Self, TagTemplateError> {
        if raw.is_empty() {
            return Err(TagTemplateError::Empty);
        }
        let mut seen: Vec<&str> = Vec::new();
        let mut rest = raw;
        while let Some((_, after)) = rest.split_once('{') {
            let (token, tail) = after
                .split_once('}')
                .ok_or(TagTemplateError::UnclosedBrace)?;
            if !Self::SUPPORTED.contains(&token) {
                return Err(TagTemplateError::UnknownPlaceholder {
                    token: token.to_owned(),
                });
            }
            if seen.contains(&token) {
                return Err(TagTemplateError::DuplicatePlaceholder {
                    token: token.to_owned(),
                });
            }
            seen.push(token);
            rest = tail;
        }
        if !seen.contains(&"version") {
            return Err(TagTemplateError::MissingVersionPlaceholder);
        }
        Ok(Self(raw.to_owned()))
    }

    /// Template text.
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// Renders the template for one release (appendix A.3).
    pub fn render(&self, name: &str, version: &Version, ecosystem: &str) -> String {
        render_with_version(self.0.as_str(), name, version, ecosystem)
    }

    /// Extracts the version out of a rendered tag for this template:
    /// `extract_version("core-v0.5.0", "core", "cargo")` on the
    /// `{name}-v{version}` template yields `0.5.0`.
    ///
    /// `{major}`/`{minor}`/`{patch}` placeholders outside `{version}` pin
    /// literal version components and are not supported for extraction
    /// (`None`); extraction covers the §8.2 shapes (`v{version}`,
    /// `{name}-v{version}`, scoped npm names).
    pub fn extract_version(&self, tag: &str, name: &str, ecosystem: &str) -> Option<Version> {
        let raw = self.0.as_str();
        let open = raw.find("{version}")?;
        let prefix_tpl = raw.get(..open)?;
        let suffix_tpl = raw.get(open + "{version}".len()..).unwrap_or_default();
        let prefix = render_static(prefix_tpl, name, ecosystem);
        let suffix = render_static(suffix_tpl, name, ecosystem);
        if prefix.contains('{') || suffix.contains('{') {
            return None;
        }
        if !tag.starts_with(&prefix) || !tag.ends_with(&suffix) {
            return None;
        }
        let middle_len = tag.len().checked_sub(prefix.len() + suffix.len())?;
        let middle = tag.get(prefix.len()..prefix.len() + middle_len)?;
        Version::parse(middle).ok()
    }
}

/// Renders placeholders that carry a concrete version.
fn render_with_version(template: &str, name: &str, version: &Version, ecosystem: &str) -> String {
    let bytes = template.as_bytes();
    let mut out = String::with_capacity(template.len() + 8);
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes.get(i) == Some(&b'{') {
            let close = (i + 1..bytes.len()).find(|off| bytes.get(*off) == Some(&b'}'));
            if let Some(close) = close {
                let token = template.get(i + 1..close).unwrap_or_default();
                match token {
                    "name" => out.push_str(name),
                    "version" => out.push_str(&version.to_string()),
                    "major" => out.push_str(&version.major.to_string()),
                    "minor" => out.push_str(&version.minor.to_string()),
                    "patch" => out.push_str(&version.patch.to_string()),
                    "ecosystem" => out.push_str(ecosystem),
                    _ => {}
                }
                i = close + 1;
                continue;
            }
        }
        let ch_len = template
            .get(i..)
            .and_then(|s| s.chars().next())
            .map_or(1, char::len_utf8);
        if let Some(chunk) = template.get(i..i + ch_len) {
            out.push_str(chunk);
        }
        i += ch_len;
    }
    out
}

/// Renders only `{name}`/`{ecosystem}`; other placeholders pass through
/// untouched (used by [`TagTemplate::extract_version`]).
fn render_static(template: &str, name: &str, ecosystem: &str) -> String {
    let bytes = template.as_bytes();
    let mut out = String::with_capacity(template.len());
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes.get(i) == Some(&b'{') {
            let close = (i + 1..bytes.len()).find(|off| bytes.get(*off) == Some(&b'}'));
            if let Some(close) = close {
                let token = template.get(i + 1..close).unwrap_or_default();
                match token {
                    "name" => out.push_str(name),
                    "ecosystem" => out.push_str(ecosystem),
                    other => {
                        out.push('{');
                        out.push_str(other);
                        out.push('}');
                    }
                }
                i = close + 1;
                continue;
            }
        }
        let ch_len = template
            .get(i..)
            .and_then(|s| s.chars().next())
            .map_or(1, char::len_utf8);
        if let Some(chunk) = template.get(i..i + ch_len) {
            out.push_str(chunk);
        }
        i += ch_len;
    }
    out
}

/// Dense index into [`Workspace::groups`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct GroupId(u32);

impl GroupId {
    /// Wraps a raw index.
    pub const fn new(raw: u32) -> Self {
        Self(raw)
    }

    /// Raw index value.
    pub const fn to_u32(self) -> u32 {
        self.0
    }
}

/// Versioning policy for a group (§5.4).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum GroupPolicy {
    /// Every package versions on its own (default).
    #[default]
    Independent,
    /// All members share one version.
    Fixed,
    /// Members move together at the same bump level.
    Linked,
}

/// A versioning-policy unit (§5.4), carrying the tag template used by its
/// members (`v{version}` for fixed, `{name}-v{version}` for independent).
#[derive(Clone, Debug)]
pub struct Group {
    /// Group id.
    pub id: GroupId,
    /// Group name (interned).
    pub name: Sym,
    /// Versioning policy.
    pub policy: GroupPolicy,
    /// Member packages.
    pub members: Vec<PkgId>,
    /// Tag template rendered for this group's releases.
    pub tag_template: TagTemplate,
}

/// One discovered package (§5.3).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Package {
    /// Dense id (== index in [`Workspace::packages`]).
    pub id: PkgId,
    /// Package name (crate name or npm name), interned.
    pub name: Sym,
    /// Ecosystem.
    pub ecosystem: Ecosystem,
    /// Package root directory, relative to the repo root (empty = repo
    /// root, §6.1).
    pub root: RelPath,
    /// Manifest path (e.g. `crates/a/Cargo.toml`).
    pub manifest: RelPath,
    /// Current version in the manifest (`None` for packages without a
    /// version — unpublishable, warn, §6.3).
    pub version: Option<Version>,
    /// Where the version comes from.
    pub version_source: VersionSource,
    /// Whether the package may be published (`publish = false` /
    /// `private: true` flip this off, §6.3/§6.4).
    pub publishable: bool,
    /// Outgoing edges to workspace members only.
    pub deps: Vec<DepEdge>,
    /// Tag template rendered for this package's releases.
    pub tag_template: TagTemplate,
    /// Changelog file, when the package owns one.
    pub changelog: Option<RelPath>,
    /// Byte site of the package's **own version value** in its manifest
    /// (additive M1.9 extension): the patch target when the plan bumps
    /// this package. For `WorkspaceInherited` versions this points into
    /// the authoritative workspace manifest (all inheritors share one
    /// site, deduplicated by the planner). `None` = the version is not
    /// editable in place (`Dynamic`) or the adapter could not locate the
    /// value (the plan then carries no own-version edit for the package).
    pub version_site: Option<ManifestSite>,
    /// Which files count as "changes to this package".
    pub include: PathFilter,
    /// Versioning group this package belongs to.
    pub group: GroupId,
    /// Manifest-proven facts consumed by the §6.5 link rules (additive
    /// discovery extension of §5.3; see `docs/adr/0006-*`).
    pub facets: crate::discover::Facets,
}

/// One dependency edge to a workspace member (§5.3).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DepEdge {
    /// Target package.
    pub to: PkgId,
    /// Edge kind.
    pub kind: DepKind,
    /// Requirement as written.
    pub req: ReqSpec,
    /// Where the requirement text lives (the edit site, §9.1).
    pub site: ManifestSite,
    /// The requirement text **as written** (sliced from the manifest at
    /// the site's first span; empty when the row was synthesized or the
    /// site carries no span). The planner's rewriter needs the raw text
    /// because `VersionReq`'s `Display` cannot reproduce bare styles
    /// (`0.4` parses as `^0.4`, appendix A.2 / ADR-0008).
    pub raw: BString,
}

/// The discovered monorepo (§6.6): packages, groups, polyglot links and
/// the shared interner. The CSR adjacency / topological order / SCC views
/// live in [`crate::graph::WorkspaceGraph`], built from a workspace after
/// discovery merges it — a view keeps the graph from ever going stale
/// while packages are still being registered; the path trie (§8.4) is
/// built by the tree-diff stage (M2.3).
#[derive(Clone, Debug, Default)]
pub struct Workspace {
    interner: Interner,
    packages: Vec<Package>,
    groups: Vec<Group>,
    links: Vec<crate::link::LinkEdge>,
}

impl Workspace {
    /// Empty workspace.
    pub fn new() -> Self {
        Self::default()
    }

    /// Interns a name in the workspace interner.
    pub fn intern(&mut self, s: &str) -> Sym {
        self.interner.intern(s)
    }

    /// Shared interner.
    pub fn interner(&self) -> &Interner {
        &self.interner
    }

    /// Registers `package` and assigns its id; the passed id field is
    /// overwritten with the assigned value.
    pub fn push_package(&mut self, mut package: Package) -> PkgId {
        let id = PkgId::new(u32::try_from(self.packages.len()).unwrap_or(u32::MAX));
        package.id = id;
        self.packages.push(package);
        id
    }

    /// All packages in registration (discovery) order.
    pub fn packages(&self) -> &[Package] {
        &self.packages
    }

    /// Package by id (`None` for a foreign id).
    pub fn package(&self, id: PkgId) -> Option<&Package> {
        self.packages.get(id.to_usize())
    }

    /// Mutable package access by id (`None` for a foreign id); used by the
    /// discovery merge to attach resolved dependency edges.
    pub fn package_mut(&mut self, id: PkgId) -> Option<&mut Package> {
        self.packages.get_mut(id.to_usize())
    }

    /// Adds a group; returns its id.
    pub fn add_group(
        &mut self,
        name: Sym,
        policy: GroupPolicy,
        members: Vec<PkgId>,
        tag_template: TagTemplate,
    ) -> GroupId {
        let id = GroupId::new(u32::try_from(self.groups.len()).unwrap_or(u32::MAX));
        self.groups.push(Group {
            id,
            name,
            policy,
            members,
            tag_template,
        });
        id
    }

    /// All groups.
    pub fn groups(&self) -> &[Group] {
        &self.groups
    }

    /// Group by id (`None` for a foreign id).
    pub fn group(&self, id: GroupId) -> Option<&Group> {
        self.groups.get(id.to_u32() as usize)
    }

    /// Finds a package by name (exact match on interned names).
    pub fn find_by_name(&self, name: &str) -> Option<PkgId> {
        self.packages
            .iter()
            .find(|p| self.interner.get(p.name) == Some(name))
            .map(|p| p.id)
    }

    /// Records a polyglot link (§6.5); duplicates are the caller's
    /// responsibility to avoid (the link detector deduplicates).
    pub fn push_link(&mut self, link: crate::link::LinkEdge) {
        self.links.push(link);
    }

    /// Polyglot links discovered for this workspace, sorted by `(from,
    /// to)` (deterministic, invariant I3).
    pub fn links(&self) -> &[crate::link::LinkEdge] {
        &self.links
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn render_expands_every_supported_placeholder() {
        let tpl =
            TagTemplate::parse("{name}-{major}.{minor}.{patch}-{ecosystem}-{version}").unwrap();
        let v = Version::parse("1.2.3").unwrap();
        assert_eq!(tpl.render("core", &v, "cargo"), "core-1.2.3-cargo-1.2.3");
        assert!(
            TagTemplate::parse("{major}{minor}{patch}").is_err(),
            "a template without {{version}} is refused"
        );
    }

    #[test]
    fn group_id_reports_its_index() {
        assert_eq!(GroupId::new(0).to_u32(), 0);
        assert_eq!(GroupId::new(3).to_u32(), 3);
        assert_eq!(GroupId::new(u32::MAX).to_u32(), u32::MAX);
    }

    #[test]
    fn workspace_exposes_the_links_it_holds() {
        let mut ws = Workspace::new();
        assert_eq!(ws.links(), &[] as &[crate::link::LinkEdge]);
        let edge = crate::link::LinkEdge {
            from: PkgId::new(0),
            to: PkgId::new(1),
            mode: crate::link::LinkMode::Cascade,
            rule: crate::link::LinkRule::Explicit,
        };
        ws.push_link(edge);
        assert_eq!(ws.links(), &[edge]);
    }

    #[test]
    fn rel_path_host_path_keeps_the_forward_slash_text() {
        let rel = RelPath::new("crates/core/Cargo.toml").unwrap();
        assert_eq!(
            rel.to_path_buf(),
            std::path::PathBuf::from("crates/core/Cargo.toml")
        );
        assert_eq!(
            RelPath::new("").unwrap().to_path_buf(),
            std::path::PathBuf::new()
        );
    }

    #[test]
    fn path_filter_exposes_its_globs_and_emptiness() {
        let filter = PathFilter::new(
            vec!["crates/core/**".to_owned()],
            vec!["crates/core/docs/**".to_owned()],
        );
        assert_eq!(filter.include(), &[BString::from("crates/core/**")]);
        assert_eq!(filter.exclude(), &[BString::from("crates/core/docs/**")]);
        assert!(!filter.is_empty(), "both lists carry a glob");
        assert!(
            !PathFilter::new(vec!["crates/core/**".to_owned()], Vec::new()).is_empty(),
            "an include glob alone is not empty"
        );
        assert!(
            !PathFilter::new(Vec::new(), vec!["docs/**".to_owned()]).is_empty(),
            "an exclude glob alone is not empty"
        );
        assert!(PathFilter::new(Vec::new(), Vec::new()).is_empty());
    }

    #[test]
    fn major_version_suffix_reads_the_go_module_vn_rules() {
        assert_eq!(major_version_suffix("example.com/mod/v2"), Some(2));
        assert_eq!(major_version_suffix("example.com/mod/v10"), Some(10));
        assert_eq!(major_version_suffix("example.com/mod"), None);
        assert_eq!(major_version_suffix("example.com/mod/v1"), None);
        assert_eq!(major_version_suffix("example.com/mod/v0"), None);
        // `N` must not start with a zero, carry dots, or be empty.
        assert_eq!(major_version_suffix("example.com/mod/v02"), None);
        assert_eq!(major_version_suffix("example.com/mod/v2.1"), None);
        assert_eq!(major_version_suffix("example.com/mod/v"), None);
        // An empty component or an empty name is not a module path.
        assert_eq!(major_version_suffix("example.com//v2"), None);
        assert_eq!(major_version_suffix(""), None);
        assert_eq!(major_version_suffix("v2"), None);
    }

    #[test]
    fn extract_version_refuses_pinned_placeholders_and_half_matches() {
        // A version component pinned outside `{version}` (`{major}`)
        // leaves a brace in the rendered prefix: no extraction.
        let pinned = TagTemplate::parse("{name}-{major}-v{version}").unwrap();
        assert_eq!(
            pinned.extract_version("core-{major}-v1.2.3", "core", "cargo"),
            None
        );
        assert_eq!(
            pinned.extract_version("core-1-v1.2.3", "core", "cargo"),
            None
        );
        // A tag that matches the prefix but not the suffix is not this
        // template's tag, even when the middle parses as a version.
        let suffixed = TagTemplate::parse("{name}@{version}.x").unwrap();
        assert_eq!(
            suffixed
                .extract_version("core@1.2.3.x", "core", "cargo")
                .map(|v| v.to_string()),
            Some("1.2.3".to_owned())
        );
        assert_eq!(
            suffixed.extract_version("core@1.2.3.z", "core", "cargo"),
            None
        );
    }

    #[test]
    fn tag_template_duplicate_placeholder_still_refused() {
        assert!(matches!(
            TagTemplate::parse("{name}-{name}-v{version}"),
            Err(TagTemplateError::DuplicatePlaceholder { .. })
        ));
    }

    #[test]
    fn rel_path_validation() {
        assert!(RelPath::new("crates/core/Cargo.toml").is_some());
        assert!(RelPath::new("Cargo.toml").is_some());
        // The empty path names the repository root (§6.1 root packages).
        assert!(RelPath::new("").is_some());
        assert!(RelPath::new("/abs").is_none());
        assert!(RelPath::new("a//b").is_none());
        assert!(RelPath::new("a/../b").is_none());
        assert!(RelPath::new("./a").is_none());
        assert!(RelPath::new("a\\b").is_none());
        let root = RelPath::new("crates/core").unwrap();
        let file = RelPath::new("Cargo.toml").unwrap();
        assert_eq!(root.join(&file).as_str(), "crates/core/Cargo.toml");
        assert_eq!(root.file_name(), "core");
        let repo_root = RelPath::new("").unwrap();
        assert_eq!(repo_root.join(&file).as_str(), "Cargo.toml");
        assert_eq!(repo_root.file_name(), "");
    }

    #[test]
    fn tag_template_roundtrip_and_extraction() {
        let tpl = TagTemplate::parse("{name}-v{version}").unwrap();
        let v = Version::parse("0.5.0").unwrap();
        assert_eq!(tpl.render("core", &v, "cargo"), "core-v0.5.0");
        assert_eq!(
            tpl.extract_version("core-v0.5.0", "core", "cargo"),
            Some(v.clone())
        );
        assert_eq!(tpl.extract_version("other-v0.5.0", "core", "cargo"), None);
        let scoped = TagTemplate::parse("@scope/{name}@{version}").unwrap();
        assert_eq!(
            scoped
                .extract_version("@scope/cli@1.2.3", "cli", "npm")
                .map(|v| v.to_string()),
            Some("1.2.3".to_owned())
        );
        let bare = TagTemplate::parse("v{version}").unwrap();
        assert_eq!(bare.render("anything", &v, "cargo"), "v0.5.0");
    }

    #[test]
    fn tag_template_errors() {
        assert!(matches!(
            TagTemplate::parse(""),
            Err(TagTemplateError::Empty)
        ));
        assert!(matches!(
            TagTemplate::parse("{version"),
            Err(TagTemplateError::UnclosedBrace)
        ));
        assert!(matches!(
            TagTemplate::parse("{naame}"),
            Err(TagTemplateError::UnknownPlaceholder { .. })
        ));
        assert!(matches!(
            TagTemplate::parse("release"),
            Err(TagTemplateError::MissingVersionPlaceholder)
        ));
        assert!(matches!(
            TagTemplate::parse("{version}-{version}"),
            Err(TagTemplateError::DuplicatePlaceholder { .. })
        ));
    }

    /// The appendix-A.3 independent default is a real template: the
    /// constructor's bypass of `parse` is pinned by this test, so the
    /// guarantee lives in the pinned constant instead of a runtime
    /// `unreachable!` (the discover crate's former default-template
    /// helper carried the panic surface).
    #[test]
    fn independent_default_is_a_valid_template() {
        let parsed = TagTemplate::parse(TagTemplate::INDEPENDENT_DEFAULT).unwrap();
        assert_eq!(parsed, TagTemplate::independent_default());
        assert_eq!(
            TagTemplate::independent_default().as_str(),
            "{name}-v{version}"
        );
    }

    #[test]
    fn workspace_registration_and_lookup() {
        let mut ws = Workspace::new();
        let name = ws.intern("core");
        let pkg = Package {
            id: PkgId::FIRST,
            name,
            ecosystem: Ecosystem::Cargo,
            root: RelPath::new("crates/core").unwrap(),
            manifest: RelPath::new("crates/core/Cargo.toml").unwrap(),
            version: Some(Version::parse("0.4.1").unwrap()),
            version_source: VersionSource::Local,
            publishable: true,
            deps: Vec::new(),
            tag_template: TagTemplate::parse("{name}-v{version}").unwrap(),
            changelog: None,
            version_site: None,
            include: PathFilter::new(Vec::new(), Vec::new()),
            group: GroupId::new(0),
            facets: crate::discover::Facets::default(),
        };
        let id = ws.push_package(pkg);
        assert_eq!(id, PkgId::new(0));
        assert_eq!(ws.find_by_name("core"), Some(id));
        assert_eq!(ws.package(id).map(|p| p.publishable), Some(true));
        assert_eq!(ws.package(PkgId::new(9)), None);
        let gid = ws.add_group(
            name,
            GroupPolicy::Fixed,
            vec![id],
            TagTemplate::parse("v{version}").unwrap(),
        );
        assert_eq!(ws.group(gid).map(|g| g.policy), Some(GroupPolicy::Fixed));
        assert_eq!(Ecosystem::Cargo.resolve(ws.interner()), "cargo");
    }
}
