//! [`EcosystemAdapter`] implementation for the Blood language (M8,
//! ADR-0064).
//!
//! Parses `package.blood` and `workspace.blood` with the hand-rolled
//! block-literal parser of [`grammar`] at the VERIFIED reference
//! grammar (`docs/research/blood-manifests.md`: `blood guide packages`
//! on toolchain 0.0.25 plus the real `elcoosp` repositories).
//!
//! Blood is a **tag-only** ecosystem with a **repository-level** tag: it
//! has no central registry (*"push it to Git and tag it (`git tag v0.1.0
//! && git push --tags`). Others add `github:owner/mylib@v0.1.0`, with
//! `--path` for a folder in a bigger repository."*), one `v{version}`
//! tag releases the whole repository, and the manifest `version:` row
//! is optional and not maintained in the real libraries (glotte stays at
//! `0.1.0` through `v0.5.0`; clot has none). Every member row is
//! therefore [`RawVersionSource::Tag`] with the repository-root tag
//! template `v{version}`, no editable version site, no publish decision
//! (the tag is the artifact), and the repo-root `CHANGELOG.md`.
//!
//! Workspaces ride `workspace.blood`'s `members` list — directory names
//! and globs (`pkg/*` one level, `pkg/**` all, `.` the root). Without a
//! `workspace.blood` only the root `package.blood` is the package;
//! nested manifests nothing claims are skipped (the orphan-manifest
//! posture). Internal edges are the workspace-proven ones: a dep with
//! no source resolves by name to a member, and `.Path { path }`
//! resolves relative to the package root to a member directory; `.Blood`
//! and `.Git` pins stay external.

use std::collections::BTreeSet;

use halyard_core::EcosystemAdapter;
use halyard_core::discover::{
    DiscoverCtx, DiscoverError, Facets, ManifestFormat, RawDep, RawPackage, RawVersionSource,
};
use halyard_core::package::{DepKind, Ecosystem, ManifestSite, PathFilter, RelPath, ReqSpec, Span};

pub mod edit;
pub mod grammar;
pub mod tag;

/// The Blood adapter (§7.3 discovery + tag-only planning subset).
#[derive(Clone, Copy, Debug, Default)]
pub struct BloodAdapter;

impl BloodAdapter {
    /// New adapter.
    pub fn new() -> Self {
        Self
    }
}

/// The release version the `package.blood` **bytes** carry — always
/// `None`: the repository `vX.Y.Z` tag is the version truth and the
/// manifest `version:` row is optional and not maintained (ADR-0064
/// D1). The probe input the tag-target pinpoint walk consumes for the
/// blood ecosystem (see `halyard_git::tag_target::ManifestVersionProbe`;
/// the git engine never parses manifests itself): a Blood manifest has
/// no version to pinpoint, so its targets keep the documented HEAD
/// fallback.
#[must_use]
pub fn manifest_version(_bytes: &[u8]) -> Option<String> {
    None
}

impl EcosystemAdapter for BloodAdapter {
    fn id(&self) -> &'static str {
        "blood"
    }

    fn discover(&self, ctx: &DiscoverCtx) -> Result<Vec<RawPackage>, DiscoverError> {
        let (members, mut warnings) = member_dirs(ctx)?;
        if members.is_empty() {
            return Ok(Vec::new());
        }
        let mut parsed: Vec<(String, grammar::Package)> = Vec::with_capacity(members.len());
        for dir in &members {
            let manifest_path = manifest_of(dir);
            let Some(bytes) = ctx.file(&manifest_path) else {
                // Unreachable through member_dirs (a member without a
                // committed manifest is skipped there); fail closed.
                continue;
            };
            let text = utf8(bytes, &manifest_path)?;
            let package = grammar::parse_package(text)
                .map_err(|error| manifest_error(&manifest_path, error.to_string()))?;
            if package.name.is_none() {
                return Err(manifest_error(
                    &manifest_path,
                    "`Package` carries no `name` field — the identity has no documented \
                     default (`name` is the one required manifest field)"
                        .to_owned(),
                ));
            }
            parsed.push((dir.clone(), package));
        }
        let names: BTreeSet<&str> = parsed
            .iter()
            .filter_map(|(_, package)| package.name.as_deref())
            .collect();
        let roots: BTreeSet<&str> = members.iter().map(String::as_str).collect();
        let mut rows = Vec::with_capacity(parsed.len());
        for (dir, package) in &parsed {
            rows.push(row(dir, package, &names, &roots)?);
        }
        // The member observations ride the first row (the collection
        // channel the orchestrator aggregates).
        if let Some(first) = rows.first_mut() {
            first.warnings.append(&mut warnings);
        }
        Ok(rows)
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

/// The package.blood path of a member directory (empty = the repository
/// root).
fn manifest_of(dir: &str) -> String {
    if dir.is_empty() {
        "package.blood".to_owned()
    } else {
        format!("{dir}/package.blood")
    }
}

/// Builds one raw package row from a parsed `package.blood` (ADR-0064
/// D3): tag-only (`RawVersionSource::Tag`, no editable site), the
/// repository-root tag template, the repo-root changelog, no publish
/// decision.
fn row(
    dir: &str,
    package: &grammar::Package,
    names: &BTreeSet<&str>,
    roots: &BTreeSet<&str>,
) -> Result<RawPackage, DiscoverError> {
    let manifest_path = manifest_of(dir);
    let Some(name) = package.name.clone() else {
        return Err(manifest_error(
            &manifest_path,
            "`Package` carries no `name` field".to_owned(),
        ));
    };
    let manifest = RelPath::new(&manifest_path).ok_or_else(|| {
        manifest_error(
            &manifest_path,
            "manifest path is not a normalized repo-relative path".to_owned(),
        )
    })?;
    let mut deps = Vec::new();
    for (dep, kind) in package
        .deps
        .iter()
        .map(|dep| (dep, DepKind::Normal))
        .chain(package.test_deps.iter().map(|dep| (dep, DepKind::Dev)))
    {
        let pin = dep.pin_text();
        let internal = is_internal(dep, dir, names, roots);
        deps.push(RawDep {
            name: dep.name.clone(),
            kind,
            req: ReqSpec::Other {
                raw: halyard_core::BString::from(pin.as_str()),
            },
            site: ManifestSite {
                file: manifest.clone(),
                spans: vec![Span {
                    start: dep.name_span.0,
                    end: dep.name_span.1,
                }],
            },
            raw: halyard_core::BString::from(pin.as_str()),
            internal,
        });
    }
    Ok(RawPackage {
        name,
        ecosystem: Ecosystem::Blood,
        root: dir.to_owned(),
        manifest: manifest_path,
        // Tag-only (ADR-0064 D1): the repository release tag carries the
        // version; the optional manifest `version:` row is not trusted.
        version: None,
        version_source: RawVersionSource::Tag,
        publishable: false,
        deps,
        tag_template: Some(tag::template()),
        // One repository-root changelog: the changelog stage groups
        // releases sharing this file into one document.
        changelog: Some("CHANGELOG.md".to_owned()),
        version_site: None,
        include: PathFilter::new(Vec::new(), Vec::new()),
        facets: Facets::default(),
        warnings: Vec::new(),
    })
}

/// Whether a dependency row is a workspace-proven internal edge: a
/// no-source dep naming a member, or a `.Path` resolving to a member
/// root. `.Blood` and `.Git` pins are external.
fn is_internal(
    dep: &grammar::Dep,
    dir: &str,
    names: &BTreeSet<&str>,
    roots: &BTreeSet<&str>,
) -> bool {
    match &dep.source {
        grammar::DepSource::ByName => names.contains(dep.name.as_str()),
        grammar::DepSource::Path(path) => {
            resolve_relative(dir, path).is_some_and(|resolved| roots.contains(resolved.as_str()))
        }
        grammar::DepSource::Blood | grammar::DepSource::Git(_) => false,
    }
}

/// Resolves a package-relative path against the package directory;
/// `None` when the path is absolute or escapes the repository root.
fn resolve_relative(dir: &str, path: &str) -> Option<String> {
    if path.starts_with('/') {
        return None;
    }
    let mut segments: Vec<&str> = if dir.is_empty() {
        Vec::new()
    } else {
        dir.split('/').collect()
    };
    for segment in path.split('/') {
        match segment {
            "" | "." => {}
            ".." => {
                segments.pop()?;
            }
            other => segments.push(other),
        }
    }
    Some(segments.join("/"))
}

/// The member directories of the repository (ADR-0064 D2): a
/// `workspace.blood` members list expanded against the committed tree,
/// or the root `package.blood` when no workspace file exists. A
/// members entry with no `package.blood` in the committed tree (the
/// real glotte workspace names a gitignored vendored directory) is
/// skipped with a `missing-member` discovery warning.
fn member_dirs(
    ctx: &DiscoverCtx,
) -> Result<(Vec<String>, Vec<halyard_core::discover::DiscoveryWarning>), DiscoverError> {
    let Some(bytes) = ctx.file("workspace.blood") else {
        return Ok((
            if ctx.file("package.blood").is_some() {
                vec![String::new()]
            } else {
                Vec::new()
            },
            Vec::new(),
        ));
    };
    let text = utf8(bytes, "workspace.blood")?;
    let workspace = grammar::parse_workspace(text)
        .map_err(|error| manifest_error("workspace.blood", error.to_string()))?;
    let dirs = ctx.dirs();
    let mut members: BTreeSet<String> = BTreeSet::new();
    let mut warnings: Vec<halyard_core::discover::DiscoveryWarning> = Vec::new();
    for raw in &workspace.members {
        let normalized = normalize_member(raw)?;
        if normalized.contains('*') {
            let mut matched = 0usize;
            for dir in &dirs {
                if glob_match(&normalized, dir) && ctx.file(&manifest_of(dir)).is_some() {
                    members.insert((*dir).to_owned());
                    matched += 1;
                }
            }
            if matched == 0 {
                warnings.push(missing_member(raw));
            }
        } else if ctx.file(&manifest_of(&normalized)).is_some() {
            members.insert(normalized);
        } else {
            warnings.push(missing_member(raw));
        }
    }
    Ok((members.into_iter().collect(), warnings))
}

/// The `missing-member` warning for a `workspace.blood` members entry
/// with no `package.blood` in the committed tree.
fn missing_member(raw: &str) -> halyard_core::discover::DiscoveryWarning {
    halyard_core::discover::DiscoveryWarning {
        code: "missing-member",
        subject: raw.to_owned(),
        message: format!(
            "workspace.blood names member {raw:?} but the committed tree holds no \
             package.blood there; the entry is skipped"
        ),
    }
}

/// Normalizes one `members` entry to a repo-relative directory (`.` and
/// `./` name the root, `./pkg/a` → `pkg/a`); an absolute path or a path
/// escaping the repository root is a grammar failure (`E-DISC-GLOB`).
fn normalize_member(raw: &str) -> Result<String, DiscoverError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.starts_with('/') {
        return Err(DiscoverError::Glob {
            pattern: raw.to_owned(),
            message: "an empty or absolute member path cannot name a package in the committed \
                      tree"
                .to_owned(),
        });
    }
    let without_prefix = trimmed.strip_prefix("./").unwrap_or(trimmed);
    let normalized = without_prefix.trim_end_matches('/');
    let normalized = if normalized == "." || normalized.is_empty() {
        String::new()
    } else {
        normalized.to_owned()
    };
    if normalized.split('/').any(|c| c == ".." || c == ".") {
        return Err(DiscoverError::Glob {
            pattern: raw.to_owned(),
            message: "a member path outside the committed tree cannot be planned".to_owned(),
        });
    }
    Ok(normalized)
}

/// Blood member glob matching: `*` matches within one path segment,
/// `**` any number of segments (`pkg/*` is one level, `pkg/**` all).
fn glob_match(pattern: &str, path: &str) -> bool {
    let pattern_segments: Vec<&str> = pattern.split('/').collect();
    let path_segments: Vec<&str> = path.split('/').collect();
    segments_match(&pattern_segments, &path_segments)
}

/// Matches one pattern segment against one path segment.
///
/// Both matchers are linear-time two-pointer scans (one remembered star
/// position, one remembered resume point), never the naive recursive
/// backtracker: a `workspace.blood` members list is manifest input, so a
/// pattern like `*a*a*a*…*b` must not be able to hang the planner.
fn segments_match(pattern: &[&str], path: &[&str]) -> bool {
    let mut p = 0usize;
    let mut i = 0usize;
    let mut star: Option<usize> = None;
    let mut mark = 0usize;
    while let Some(dir) = path.get(i) {
        match pattern.get(p) {
            Some(&"**") => {
                star = Some(p);
                p += 1;
                mark = i;
            }
            Some(&segment) if segment_match(segment, dir) => {
                p += 1;
                i += 1;
            }
            _ => match star {
                Some(s) => {
                    mark += 1;
                    i = mark;
                    p = s + 1;
                }
                None => return false,
            },
        }
    }
    while pattern.get(p) == Some(&"**") {
        p += 1;
    }
    p == pattern.len()
}

fn segment_match(pattern: &str, text: &str) -> bool {
    wildcard_match(pattern.as_bytes(), text.as_bytes())
}

fn wildcard_match(pattern: &[u8], text: &[u8]) -> bool {
    let mut p = 0usize;
    let mut t = 0usize;
    let mut star: Option<usize> = None;
    let mut mark = 0usize;
    while let Some(&byte) = text.get(t) {
        match pattern.get(p) {
            Some(&b'*') => {
                star = Some(p);
                p += 1;
                mark = t;
            }
            Some(&candidate) if candidate == byte => {
                p += 1;
                t += 1;
            }
            _ => match star {
                Some(s) => {
                    mark += 1;
                    t = mark;
                    p = s + 1;
                }
                None => return false,
            },
        }
    }
    while pattern.get(p) == Some(&b'*') {
        p += 1;
    }
    p == pattern.len()
}

fn utf8<'a>(bytes: &'a [u8], file: &str) -> Result<&'a str, DiscoverError> {
    std::str::from_utf8(bytes).map_err(|_| DiscoverError::Manifest {
        file: file.to_owned(),
        format: ManifestFormat::Blood,
        message: "manifest is not valid UTF-8".to_owned(),
        span: None,
    })
}

fn manifest_error(file: &str, message: String) -> DiscoverError {
    DiscoverError::Manifest {
        file: file.to_owned(),
        format: ManifestFormat::Blood,
        message,
        span: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn globs_match_blood_member_shapes() {
        assert!(glob_match("pkg/*", "pkg/clot"));
        assert!(!glob_match("pkg/*", "pkg/clot/nested"));
        assert!(glob_match("pkg/**", "pkg/clot/nested"));
        assert!(glob_match("pkg/**", "pkg/clot"));
        assert!(glob_match("glotte.*", "glotte.cli"));
        assert!(!glob_match("glotte.*", "glotte"));
        assert!(glob_match("**", "a/b/c"));
    }

    #[test]
    fn star_globs_follow_the_manifest_shapes() {
        assert!(glob_match("pkg/*/sub", "pkg/clot/sub"));
        assert!(glob_match("a*b*c", "axxbyyc"));
        assert!(glob_match("a*b*c", "abbbc"));
        assert!(!glob_match("a*b*c", "ac"));
        assert!(!glob_match("a*b*c", "ab"));
        assert!(glob_match("*.blood", "x.blood"));
        assert!(glob_match("", ""));
        assert!(!glob_match("", "a"));
        assert!(glob_match("**/*", "a/b/c"));
        assert!(!glob_match("pkg/*", "pkg"));
    }

    /// A `workspace.blood` members list is manifest input: the naive
    /// recursive backtracker took minutes on a pattern like
    /// `*a*a*a*…*b`, so both matchers are linear scans now. This case
    /// would hang the old implementation (12 repetitions already took
    /// 5 s, 16 took 18 s) and is instant here.
    #[test]
    fn hostile_member_globs_match_in_linear_time() {
        let pattern = format!("{}b", "*a".repeat(40));
        let text = "a".repeat(200);
        assert!(!wildcard_match(pattern.as_bytes(), text.as_bytes()));

        let mut segments: Vec<&str> = vec!["**"; 40];
        segments.push("b");
        let path: Vec<&str> = vec!["a"; 200];
        assert!(!segments_match(&segments, &path));
    }

    #[test]
    fn relative_paths_resolve_from_the_package_root() {
        assert_eq!(resolve_relative("", "corpus").as_deref(), Some("corpus"));
        assert_eq!(
            resolve_relative("cli", "../corpus").as_deref(),
            Some("corpus")
        );
        assert_eq!(resolve_relative("a/b", "../c").as_deref(), Some("a/c"));
        assert_eq!(resolve_relative("", ".."), None);
        assert_eq!(resolve_relative("", "/abs"), None);
        assert_eq!(resolve_relative("a", "./b").as_deref(), Some("a/b"));
    }
}
