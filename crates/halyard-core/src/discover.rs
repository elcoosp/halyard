//! The discovery seam (§6, §7.3): the [`EcosystemAdapter`] trait, the
//! [`DiscoverCtx`] input the orchestrator hands to adapters, and the
//! [`RawPackage`]/[`RawDep`] rows adapters return before the orchestrator
//! merges them into a `Workspace`.
//!
//! Design notes:
//!
//! * Adapters are **pure**: they receive the committed file inventory and
//!   manifest contents through [`DiscoverCtx`] and never read the
//!   filesystem or spawn processes (invariant I5/I6). The orchestrator
//!   (`halyard-discover`) owns the walk and the reads.
//! * Everything is a plain-data row with `String` names; the orchestrator
//!   interns them into the `Workspace` interner (§5.1).
//! * The trait carries the implemented §7.3 surface: `discover`
//!   (M1.5/M1.6) and `edit_versions` (M3.1/M3.3 — the manifest edit
//!   subset over the plan's byte patches, §5.8/§9.1). The remaining §7.3
//!   methods (`patch_lockfile`, `publish`, …) stay absent until their
//!   milestones land (M3.2/M3.4/M5); shipping a stubbed method is
//!   forbidden (TASK §2.2). The omission is tracked in `PROGRESS.md`.

use std::collections::{BTreeMap, BTreeSet};

use bstr::BString;
use semver::Version;

use crate::package::{DepKind, Ecosystem, ManifestSite, PathFilter, ReqSpec, Span, TagTemplate};

/// The orchestrator-provided view of the repository (§6.1/§7.3): the
/// committed file inventory plus the contents of every manifest-shaped
/// file. Deterministic by construction — both containers are ordered by
/// [`RelPath`], so adapter iteration order never depends on filesystem
/// order (invariant I3).
///
/// [`RelPath`]: crate::package::RelPath
#[derive(Clone, Debug, Default)]
pub struct DiscoverCtx {
    tree: BTreeSet<RelPathKey>,
    contents: BTreeMap<RelPathKey, BString>,
}

/// Newtype so both maps stay sorted by path text.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
struct RelPathKey(BString);

/// One `[[generic]]` declaration (M8 ADR-0062): a config-declared
/// package whose version lives in `file` at the text the `pattern`'s
/// named `version` capture group spans. Plain data — the loader
/// validates the grammar (`E-CFG-GENERIC`: the pattern compiles and
/// carries exactly one named `version` group; the file is a normalized
/// repo-relative path; names and files are unique), the adapter turns
/// each declaration into a [`RawPackage`] row.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct GenericFileSpec {
    /// The package name (the identity the plan, tags and reports use).
    pub name: String,
    /// The version file (normalized, repo-relative).
    pub file: String,
    /// The locator pattern: the `regex` crate's syntax, exactly one
    /// named capture group `version` spanning the version text (the
    /// VERIFIED prior-art grammar,
    /// `docs/research/generic-version-files.md` §1.1).
    pub pattern: String,
}

impl RelPathKey {
    fn new(path: &str) -> Option<Self> {
        crate::package::RelPath::new(path)
            // The file inventory holds files only: the empty path names
            // the repository *root* (a directory, §6.1), never a file.
            .filter(|_| !path.is_empty())
            .map(|_| Self(BString::from(path)))
    }
    fn as_str(&self) -> &str {
        std::str::from_utf8(&self.0).unwrap_or_default()
    }
}

impl DiscoverCtx {
    /// Empty context.
    pub fn new() -> Self {
        Self::default()
    }

    /// Registers one file (its inventory entry and its bytes). Returns
    /// `false` when `path` is not a normalized repo-relative path — the
    /// file is then ignored rather than half-registered.
    pub fn insert_file(&mut self, path: &str, bytes: Vec<u8>) -> bool {
        let Some(key) = RelPathKey::new(path) else {
            return false;
        };
        self.tree.insert(key.clone());
        self.contents.insert(key, BString::from(bytes));
        true
    }

    /// Contents of one registered file (`None` for inventory-only paths).
    pub fn file(&self, path: &str) -> Option<&[u8]> {
        self.contents
            .get(&RelPathKey(BString::from(path)))
            .map(std::convert::AsRef::as_ref)
    }

    /// The committed file inventory, sorted by path.
    pub fn tree(&self) -> impl Iterator<Item = &str> + '_ {
        self.tree.iter().map(RelPathKey::as_str)
    }

    /// All directories implied by the inventory (every proper ancestor of
    /// every file), sorted. Root is not listed (its path is empty).
    pub fn dirs(&self) -> Vec<&str> {
        let mut out: BTreeSet<&str> = BTreeSet::new();
        for key in &self.tree {
            let path = key.as_str();
            for (end, _) in path.match_indices('/') {
                if let Some(dir) = path.get(..end)
                    && !dir.is_empty()
                {
                    out.insert(dir);
                }
            }
        }
        out.into_iter().collect()
    }
}

/// Where a [`RawPackage`]'s version is written — the raw-string mirror of
/// [`VersionSource`](crate::package::VersionSource) before interning.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RawVersionSource {
    /// Written in the package's own manifest.
    Local,
    /// Inherited from a workspace manifest (e.g. `version.workspace =
    /// true`); `file` is the authoritative manifest, `key_path` the key
    /// inside it (§6.3).
    WorkspaceInherited {
        /// Authoritative manifest (repo-relative).
        file: String,
        /// Key path inside that manifest (e.g. `package.version`).
        key_path: String,
    },
    /// Generated by a tool; not editable in place.
    Dynamic,
    /// Carried by the repository's release tag itself; the manifest has
    /// no version row (`go.mod` modules, M8 ADR-0057 — the version comes
    /// from the release base tag per §8.2, and there is no editable site).
    Tag,
}

/// Facets collected during discovery that feed the polyglot link rules
/// (§6.5). Plain data; a facet is `true` only when the manifest proves it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Facets {
    /// Cargo `crate-type` contains `"cdylib"` (native-binding crates).
    pub cdylib: bool,
    /// Cargo package depends on `wasm-bindgen` (wasm-pack layout, §6.5).
    pub wasm_bindgen: bool,
    /// npm `package.json` carries a `napi` key or an `@napi-rs/cli`
    /// dependency (napi-rs layout, §6.5).
    pub napi: bool,
}

/// One dependency row as written in a manifest, before the orchestrator
/// resolves the target package (§5.3 `DepEdge`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RawDep {
    /// Dependency name (for Cargo renames this is the **real** package
    /// name from the `package = "…"` key, §6.3).
    pub name: String,
    /// Edge kind.
    pub kind: DepKind,
    /// Requirement as written.
    pub req: ReqSpec,
    /// Where the requirement text lives (the edit site, §9.1).
    pub site: ManifestSite,
    /// The requirement text **as written** (sliced from the manifest at
    /// the site's first span; empty when synthesized). Carried so the
    /// planner's rewriter preserves the original operator style
    /// (`0.4` → `0.5`, not `^0.5`; appendix A.2, ADR-0008).
    pub raw: BString,
    /// True when the manifest **proves** the requirement targets a
    /// workspace member (`workspace = true`, a `workspace:`/`file:`/
    /// `link:`/`catalog:` protocol, or a repo-internal path). Plain
    /// version requirements are registry-resolved by cargo/pnpm even when
    /// the name matches a member, so they are *not* internal (this is
    /// what makes the differential comparison against `cargo metadata`
    /// exact).
    pub internal: bool,
}

/// A non-fatal observation made during discovery (§6.3: packages without a
/// version are treated as unpublishable *and warned*; `[patch]` sections
/// are ignored with a warning).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DiscoveryWarning {
    /// Stable warning tag, e.g. `no-version`, `external-dep`,
    /// `ignored-section`.
    pub code: &'static str,
    /// Subject the warning is about (package name or manifest path).
    pub subject: String,
    /// Human-readable detail (rendered by `halyard doctor`, M1.10).
    pub message: String,
}

/// One discovered package row (§5.3, pre-merge). The orchestrator assigns
/// [`crate::id::PkgId`]s, interns names and resolves `deps` against the merged set.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RawPackage {
    /// Package name (crate name or npm name, scoped names included).
    pub name: String,
    /// Ecosystem (adapters produce built-ins only).
    pub ecosystem: Ecosystem,
    /// Package root directory, repo-relative and forward-slash normalized
    /// (empty string = repo root, §6.1 single-package mode).
    pub root: String,
    /// Manifest path (e.g. `crates/a/Cargo.toml`).
    pub manifest: String,
    /// Current version (`None` = no/invalid version in the manifest;
    /// unpublishable, warned, §6.3).
    pub version: Option<Version>,
    /// Where the version comes from.
    pub version_source: RawVersionSource,
    /// Whether the package may be published (`publish = false` /
    /// `private: true`, §6.3/§6.4).
    pub publishable: bool,
    /// Outgoing dependency rows (resolved to edges at merge time).
    pub deps: Vec<RawDep>,
    /// Tag template override (`package.metadata.halyard.tag_style`); `None`
    /// keeps the group default (appendix A.3).
    pub tag_template: Option<TagTemplate>,
    /// Changelog file, when the manifest names one.
    pub changelog: Option<String>,
    /// Byte site of the package's own version value (see
    /// [`crate::package::Package::version_site`]): the file plus the span
    /// of the version text. `None` when the package has no usable version
    /// or the value is not editable in place.
    pub version_site: Option<ManifestSite>,
    /// include/exclude globs (currently only via config overrides; the
    /// default filter accepts everything).
    pub include: PathFilter,
    /// Link-rule facets (§6.5).
    pub facets: Facets,
    /// Non-fatal observations (§6.3).
    pub warnings: Vec<DiscoveryWarning>,
}

/// Manifest syntax of a [`DiscoverError::Manifest`] failure.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ManifestFormat {
    /// `Cargo.toml` (parsed with `toml_edit` spans, §6.2).
    Toml,
    /// `package.json` (hand-written span scanner per ADR-0001, §6.4).
    Json,
    /// `pnpm-workspace.yaml` (restricted YAML subset scanner, §19.2).
    Yaml,
    /// `go.mod` / `go.work` (the Go module line grammar, hand-written
    /// lexer, M8 ADR-0057).
    Gomod,
    /// `pom.xml` (the Maven POM subset scanner, hand-written, M8 ADR-0058).
    Pom,
    /// `.csproj` (the `MSBuild` project-file subset scanner, hand-written,
    /// M8 ADR-0059).
    Csproj,
    /// `pubspec.yaml` (the pub/YAML subset scanner, hand-written,
    /// M8 ADR-0060).
    Pubspec,
    /// `*.gemspec` (the Ruby/`Gem::Specification` subset scanner,
    /// hand-written, M8 ADR-0061).
    Gemspec,
    /// A `Dockerfile` (the Dockerfile-reference subset scanner,
    /// hand-written, M8 ADR-0063).
    Dockerfile,
    /// A `build.gradle` / `build.gradle.kts` (the Gradle build-file
    /// literal-assignment subset scanner, hand-written, M8 ADR-0058
    /// continued — the Maven/Gradle cell's Gradle half).
    GradleBuild,
    /// A config-declared plain-text version file (`[[generic]]`, M8
    /// ADR-0062) — the file is user-defined text located by the
    /// declared regex; the format any manifest error on it reports.
    Text,
    /// A Blood manifest (`package.blood` / `workspace.blood` — the
    /// hand-rolled block-literal parser, M8 ADR-0064).
    Blood,
}

/// Discovery errors (§15.4 `E-DISC-*`). Every variant carries a stable
/// code documented at `docs/errors/`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DiscoverError {
    /// A filesystem step of the orchestrator walk failed
    /// (`E-DISC-IO`).
    Io {
        /// The path the orchestrator tried to read.
        path: String,
        /// The underlying `io::Error` text.
        message: String,
    },
    /// A manifest failed to parse or carries an impossible combination
    /// (`E-DISC-MANIFEST`).
    Manifest {
        /// Repo-relative manifest path.
        file: String,
        /// Manifest syntax.
        format: ManifestFormat,
        /// What is wrong (rendered with source context by the CLI).
        message: String,
        /// Byte span of the offending text, when known.
        span: Option<Span>,
    },
    /// A workspace member defines its own `[workspace]` — nested
    /// workspaces are rejected with guidance (§6.3, `E-DISC-NESTED-WS`).
    NestedWorkspace {
        /// Manifest of the enclosing workspace root.
        outer: String,
        /// Manifest of the nested workspace root.
        inner: String,
    },
    /// A member pattern is not a supported glob or matches nothing
    /// (`E-DISC-GLOB`).
    Glob {
        /// The offending pattern.
        pattern: String,
        /// Detail (parse failure vs zero matches).
        message: String,
    },
    /// The repository contains neither a workspace nor a package
    /// (`E-DISC-NO-PACKAGE`).
    NoPackage,
    /// Two packages in one ecosystem claim the same name
    /// (`E-DISC-DUPLICATE`).
    Duplicate {
        /// The duplicated name.
        name: String,
        /// Manifest of the first occurrence.
        first: String,
        /// Manifest of the second occurrence.
        second: String,
    },
    /// A `[[link]]` entry names a package that discovery did not find
    /// (`E-DISC-LINK-UNKNOWN`).
    UnknownLink {
        /// The unknown package name.
        name: String,
    },
}

impl DiscoverError {
    /// Stable §15.4 code of this error (used as the miette report code
    /// from M1.10 and as the `docs/errors/` page selector).
    pub fn code(&self) -> &'static str {
        match self {
            Self::Io { .. } => "E-DISC-IO",
            Self::Manifest { .. } => "E-DISC-MANIFEST",
            Self::NestedWorkspace { .. } => "E-DISC-NESTED-WS",
            Self::Glob { .. } => "E-DISC-GLOB",
            Self::NoPackage => "E-DISC-NO-PACKAGE",
            Self::Duplicate { .. } => "E-DISC-DUPLICATE",
            Self::UnknownLink { .. } => "E-DISC-LINK-UNKNOWN",
        }
    }
}

impl std::fmt::Display for DiscoverError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Io { path, message } => {
                write!(f, "failed to read {path}: {message}")
            }
            Self::Manifest {
                file,
                format,
                message,
                span,
            } => {
                write!(f, "invalid {format:?} manifest {file}: {message}")?;
                if let Some(span) = span {
                    write!(f, " (at byte {}..{})", span.start, span.end)?;
                }
                Ok(())
            }
            Self::NestedWorkspace { outer, inner } => write!(
                f,
                "nested workspace: {inner} defines its own [workspace] while already being a \
                 member of {outer}; split the repo or exclude {inner} from {outer}"
            ),
            Self::Glob { pattern, message } => {
                write!(f, "member pattern {pattern:?}: {message}")
            }
            Self::NoPackage => write!(
                f,
                "no package or workspace found: expected a Cargo.toml with [package]/[workspace], \
                 a package.json, a pyproject.toml, a go.mod, a pom.xml, a .csproj, a \
                 pubspec.yaml, a .gemspec, a Dockerfile or a package.blood at the repository root"
            ),
            Self::Duplicate {
                name,
                first,
                second,
            } => write!(
                f,
                "duplicate package name {name:?} in one ecosystem: {first} and {second}"
            ),
            Self::UnknownLink { name } => {
                write!(f, "explicit [[link]] names unknown package {name:?}")
            }
        }
    }
}

impl std::error::Error for DiscoverError {}

/// The per-ecosystem discovery + edit + lockfile seam (§7.3).
///
/// `publish` and the remaining §7.3 methods are **intentionally absent**
/// until their engines exist (M5): a trait method that is not implemented
/// end-to-end would be a stub, and stubs are forbidden (TASK §2.2).
/// `edit_versions` joined the trait in M3 with its first two end-to-end
/// implementations; `patch_lockfile` joined in M3.2 with the Cargo
/// implementation and the documented `NeedsNative` decline
/// fallback as the default for adapters without an in-memory patcher.
pub trait EcosystemAdapter: Send + Sync {
    /// Adapter identifier (`cargo`, `npm`), used in logs and diagnostics.
    fn id(&self) -> &'static str;
    /// Identify member manifests from the orchestrator-provided tree and
    /// produce raw package rows. Pure parse: no process spawn, no I/O.
    fn discover(&self, ctx: &DiscoverCtx) -> Result<Vec<RawPackage>, DiscoverError>;
    /// Apply the plan's version-rewrite patches for ONE manifest (§7.3
    /// edit subset, M3.1/M3.3): the patches are the per-file byte patches
    /// the planner emitted (§5.8 `edits`, §9.1) — requirement text and
    /// own-version rows — computed over the manifest as it exists at
    /// [`crate::plan::Plan::head`].
    ///
    /// Implementations re-apply the patches **semantically** (parse the
    /// manifest, locate the row each span targets, classify it like
    /// [`crate::rewrite::rewrite_requirement`] does, rewrite in place
    /// preserving formatting) and verify by re-parse before returning, so
    /// untouched bytes survive verbatim (invariant I4) and a drifted
    /// working tree fails closed (`EditFailure::SpanMismatch`). Pure
    /// parse+mutate over the given bytes: no process spawn, no I/O.
    fn edit_versions(
        &self,
        file: &crate::package::RelPath,
        content: &[u8],
        patches: &[crate::plan::PlanPatch],
    ) -> Result<crate::edit::EditOutcome, crate::edit::EditFailure>;
    /// Patch ONE lockfile for the plan's version moves (§7.3 lockfile
    /// subset, §9.2, M3.2): rewrite the rows cargo itself would rewrite —
    /// workspace members' `version` rows (no `source`) and `"name
    /// version"` dependency disambiguation entries — byte-in place
    /// (invariant I4), driven by [`crate::lockfile::LockfileVersionChange`]
    /// rows derived from the plan's releases.
    ///
    /// The fidelity contract (§9.2): implementations that cannot
    /// guarantee cargo-identical bytes return
    /// [`crate::lockfile::LockfileOutcome::NeedsNative`] and leave the
    /// content untouched; the orchestrator falls back to the native
    /// refresh effect step (`cargo update --workspace --offline`, §9.2
    /// rule 4). The default implementation IS that fallback: adapters
    /// without an in-memory patcher honestly
    /// decline instead of guessing. Pure parse+mutate over the given
    /// bytes: no process spawn, no I/O.
    fn patch_lockfile(
        &self,
        file: &crate::package::RelPath,
        content: &[u8],
        changes: &[crate::lockfile::LockfileVersionChange],
    ) -> Result<crate::lockfile::LockfileOutcome, crate::lockfile::LockfileFailure> {
        // The fallback ignores its inputs by design: declining is
        // independent of the lockfile bytes (§9.2 rule 4).
        let _ = (file, content, changes);
        Ok(crate::lockfile::LockfileOutcome::NeedsNative {
            reason: format!(
                "adapter {:?} has no in-memory lockfile patcher; refresh the lockfile natively",
                self.id()
            ),
        })
    }
    /// The native lockfile refresh effect step (§7.3 lockfile subset,
    /// §9.2 rule 4 / §9.3, M3.2+M3.4): run the ecosystem's own tool to
    /// rewrite the lockfile when the in-memory patcher declined
    /// ([`crate::lockfile::LockfileOutcome::NeedsNative`]) — `cargo
    /// update --workspace --offline`, `pnpm install --lockfile-only
    /// --offline`. This is the
    /// one sanctioned subprocess of the lockfile flow — argv arrays only,
    /// no shell interpolation (invariant I7) — and the *caller* verifies
    /// its effect (only workspace members may change, §9.2).
    ///
    /// The default implementation honestly reports that the adapter has
    /// no native refresh ([`crate::lockfile::NativeRefreshError::Unsupported`]):
    /// an effect step that silently did nothing would violate I2.
    fn refresh_lockfile_native(
        &self,
        ws_root: &std::path::Path,
    ) -> Result<(), crate::lockfile::NativeRefreshError> {
        // The root is irrelevant to the honest decline: no adapter tool
        // is sanctioned for this adapter at all.
        let _ = ws_root;
        Err(crate::lockfile::NativeRefreshError::Unsupported {
            adapter: self.id().to_owned(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ctx_with(files: &[(&str, &str)]) -> DiscoverCtx {
        let mut ctx = DiscoverCtx::new();
        for (path, body) in files {
            assert!(ctx.insert_file(path, body.as_bytes().to_vec()), "{path}");
        }
        ctx
    }

    #[test]
    fn ctx_inventory_and_contents() {
        let ctx = ctx_with(&[
            ("Cargo.toml", "[workspace]\nmembers = [\"a\"]\n"),
            ("a/Cargo.toml", "[package]\nname = \"a\"\n"),
            ("docs/readme.md", "hi\n"),
        ]);
        // `[workspace]\n` (12 bytes) + `members = ["a"]\n` (16 bytes).
        assert_eq!(ctx.file("Cargo.toml").map(<[u8]>::len), Some(28));
        assert!(ctx.file("a/Cargo.toml").is_some());
        assert!(ctx.file("missing").is_none());
        let dirs = ctx.dirs();
        assert_eq!(dirs, vec!["a", "docs"]);
        assert_eq!(
            ctx.tree().collect::<Vec<_>>(),
            vec!["Cargo.toml", "a/Cargo.toml", "docs/readme.md"]
        );
        assert_eq!(ctx_with(&[]).dirs(), Vec::<&str>::new());
        assert_eq!(ctx_with(&[]).tree().count(), 0);
    }

    #[test]
    fn ctx_rejects_non_normalized_paths() {
        let mut ctx = DiscoverCtx::new();
        assert!(!ctx.insert_file("/abs", b"x".to_vec()));
        assert!(!ctx.insert_file("a/../b", b"x".to_vec()));
        assert!(!ctx.insert_file("", b"x".to_vec()));
        assert!(ctx.insert_file("ok.txt", b"x".to_vec()));
    }

    #[test]
    fn insert_order_does_not_change_iteration() {
        let mut a = DiscoverCtx::new();
        let mut b = DiscoverCtx::new();
        for (path, body) in [("z.txt", "1"), ("a.txt", "2"), ("m/x.txt", "3")] {
            a.insert_file(path, body.as_bytes().to_vec());
        }
        for (path, body) in [("m/x.txt", "3"), ("z.txt", "1"), ("a.txt", "2")] {
            b.insert_file(path, body.as_bytes().to_vec());
        }
        assert_eq!(a.tree().collect::<Vec<_>>(), b.tree().collect::<Vec<_>>());
    }

    #[test]
    fn error_codes_are_stable() {
        let e = DiscoverError::NoPackage;
        assert_eq!(e.code(), "E-DISC-NO-PACKAGE");
        let e = DiscoverError::NestedWorkspace {
            outer: "Cargo.toml".into(),
            inner: "sub/Cargo.toml".into(),
        };
        assert_eq!(e.code(), "E-DISC-NESTED-WS");
        assert!(e.to_string().contains("nested workspace"));
    }
}
