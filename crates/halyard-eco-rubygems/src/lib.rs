//! [`EcosystemAdapter`] implementation for `RubyGems` (M8, the §17
//! `RubyGems` cell — the next listed cell after `Dart/pub` (ADR-0060),
//! ADR-0061).
//!
//! Parses `.gemspec` files with the hand-rolled scanner of [`grammar`]
//! at the VERIFIED reference grammar
//! (`docs/research/rubygems-grammars.md`, from
//! `guides.rubygems.org/specification-reference/` — the
//! `Gem::Specification.new do |s|` block shape, the required attribute
//! list and *"Specifications must be deterministic"* — plus
//! `lib/rubygems/version.rb`'s `Gem::Version` pattern). Versions are
//! manifest rows — but only semver-parseable spellings are canonical
//! (the ADR-0056 discipline): *"Versions shall be represented by three
//! non-negative integers, separated by periods (e.g. 3.1.4)."* Every
//! gem-legal spelling the plan contract's semver cannot render (a
//! two-component `1.2`, the four-segment `1.2.3.1`) — and every
//! computed version the *"must be deterministic"* rule forbids — is
//! recognized-but-non-canonical: **warned, unpublishable, no edit site,
//! never rewritten**.
//!
//! `RubyGems` carries no workspace grammar: every `*.gemspec` in the
//! committed tree is a standalone package row (the gem is the package;
//! the manifest is the gemspec file). The internal edges are the
//! name-proven ones: an `add_dependency` whose gem name matches another
//! discovered gemspec — when both gems ship from one repository, the
//! requirement targets the same artifact the repo publishes, so the
//! edge drives the cascade. Every requirement string (`>= 1.1.4`, the
//! pessimistic `~>`) is a foreign grammar and rides verbatim (ADR-0006).
//!
//! `RubyGems` publishing rides the documented two-step flow (ADR-0061
//! continued — `publish::gem_build_args` / `publish::gem_push_args`):
//! `gem build <gemspec>` then `gem push <name>-<version>.gem`, the
//! credential carried by the documented `GEM_HOST_API_KEY` environment
//! pair.

use halyard_core::EcosystemAdapter;
use halyard_core::discover::{
    DiscoverCtx, DiscoverError, DiscoveryWarning, Facets, ManifestFormat, RawDep, RawPackage,
    RawVersionSource,
};
use halyard_core::package::{DepKind, Ecosystem, ManifestSite, RelPath, ReqSpec};
use semver::Version;

pub mod edit;
pub mod grammar;
pub mod publish;
pub use publish::{gem_build_args, gem_push_args};

/// The rubygems-family adapter (§7.3 discovery + manifest-edit subset).
#[derive(Clone, Copy, Debug, Default)]
pub struct RubyGemsAdapter;

impl RubyGemsAdapter {
    /// New adapter.
    pub fn new() -> Self {
        Self
    }
}

/// The release version the `.gemspec` **bytes** carry — the
/// semver-canonical pairing text when the gemspec's `version` row is a
/// canonical spelling, `None` otherwise (non-semver `Gem::Version`
/// spellings never pair; the documented HEAD fallback governs). The
/// probe input the tag-target pinpoint walk consumes for the rubygems
/// ecosystem (see `halyard_git::tag_target::ManifestVersionProbe`; the
/// git engine never parses manifests itself).
#[must_use]
pub fn manifest_version(bytes: &[u8]) -> Option<String> {
    let text = std::str::from_utf8(bytes).ok()?;
    let gemspec = grammar::parse_gemspec(text).ok()?;
    let version = gemspec.version?;
    Version::parse(&version.text).ok().map(|_| version.text)
}

impl EcosystemAdapter for RubyGemsAdapter {
    fn id(&self) -> &'static str {
        "rubygems"
    }

    fn discover(&self, ctx: &DiscoverCtx) -> Result<Vec<RawPackage>, DiscoverError> {
        // Every `.gemspec` in the committed tree (sorted walk order,
        // I3) is a candidate manifest.
        let manifests: Vec<String> = ctx
            .tree()
            .filter(|path| path.ends_with(".gemspec"))
            .map(std::borrow::ToOwned::to_owned)
            .collect();
        let mut parsed: Vec<(String, grammar::Gemspec)> = Vec::new();
        for path in &manifests {
            let Some(bytes) = ctx.file(path) else {
                continue;
            };
            let text = utf8(bytes, path)?;
            let gemspec =
                grammar::parse_gemspec(text).map_err(|error| DiscoverError::Manifest {
                    file: path.clone(),
                    format: ManifestFormat::Gemspec,
                    message: error.to_string(),
                    span: None,
                })?;
            parsed.push((path.clone(), gemspec));
        }
        // The name-proven edge set: every discovered gemspec's identity.
        let names: std::collections::BTreeSet<String> = parsed
            .iter()
            .filter_map(|(_, gemspec)| gemspec.name.as_ref().map(|name| name.text.clone()))
            .collect();
        let mut packages = Vec::new();
        for (path, gemspec) in &parsed {
            let Some(name) = &gemspec.name else {
                return Err(DiscoverError::Manifest {
                    file: path.clone(),
                    format: ManifestFormat::Gemspec,
                    message: "the gemspec has no `name` attribute row — the identity has no \
                              documented default (the specification reference lists `name` \
                              among the required gemspec attributes)"
                        .to_owned(),
                    span: None,
                });
            };
            let external = external_version(ctx, path, &name.text);
            packages.push(row(path, name, gemspec, &names, external.as_ref())?);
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

fn utf8<'a>(bytes: &'a [u8], file: &str) -> Result<&'a str, DiscoverError> {
    std::str::from_utf8(bytes).map_err(|_| DiscoverError::Manifest {
        file: file.to_owned(),
        format: ManifestFormat::Gemspec,
        message: "manifest is not valid UTF-8".to_owned(),
        span: None,
    })
}

/// The repo-relative directory of a gemspec path
/// (`app.gemspec` → the root, `gems/app/app.gemspec` → `gems/app`).
fn dir_of(manifest_path: &str) -> String {
    manifest_path
        .rsplit_once('/')
        .map_or(String::new(), |(dir, _)| dir.to_owned())
}

/// Builds one raw package row from a parsed gemspec (§6.1 merge row);
/// the gemspec's `name` row is present by construction (the caller
/// refuses a nameless gemspec before assembling).
fn row(
    manifest_path: &str,
    name: &grammar::ValueField,
    gemspec: &grammar::Gemspec,
    names: &std::collections::BTreeSet<String>,
    external: Option<&ResolvedVersion>,
) -> Result<RawPackage, DiscoverError> {
    let manifest = RelPath::new(manifest_path).ok_or_else(|| DiscoverError::Manifest {
        file: manifest_path.to_owned(),
        format: ManifestFormat::Gemspec,
        message: "manifest path is not a normalized repo-relative path".to_owned(),
        span: None,
    })?;
    let mut warnings: Vec<DiscoveryWarning> = Vec::new();
    for scan in &gemspec.warnings {
        if external.is_some() && scan.code == "non-canonical-version" {
            continue;
        }
        warnings.push(DiscoveryWarning {
            code: scan.code,
            subject: manifest_path.to_owned(),
            message: scan.message.clone(),
        });
    }
    let (version, site) = row_version(manifest_path, name, gemspec, external, &mut warnings)?;
    let deps: Vec<RawDep> = gemspec
        .deps
        .iter()
        .map(|dep| dep_row(dep, DepKind::Normal, &manifest, name, names))
        .chain(
            gemspec
                .dev_deps
                .iter()
                .map(|dep| dep_row(dep, DepKind::Dev, &manifest, name, names)),
        )
        .collect();
    Ok(RawPackage {
        name: name.text.clone(),
        ecosystem: Ecosystem::RubyGems,
        root: dir_of(manifest_path),
        manifest: manifest_path.to_owned(),
        version,
        version_source: RawVersionSource::Local,
        // ADR-0061 continued: the `gem build`/`gem push` argv arm
        // landed (the documented two-step flow, `publish::gem_build_args`
        // / `publish::gem_push_args`); the credential rides the
        // documented `GEM_HOST_API_KEY` environment pair (I7).
        publishable: true,
        deps,
        tag_template: None,
        changelog: None,
        version_site: site,
        include: halyard_core::package::PathFilter::new(Vec::new(), Vec::new()),
        facets: Facets::default(),
        warnings,
    })
}

/// The row's version and edit site: the gemspec's literal first, then
/// an external `version.rb` / `VERSION` resolution, else the existing
/// warning shape (non-canonical or no-version).
fn row_version(
    manifest_path: &str,
    name: &grammar::ValueField,
    gemspec: &grammar::Gemspec,
    external: Option<&ResolvedVersion>,
    warnings: &mut Vec<DiscoveryWarning>,
) -> Result<(Option<Version>, Option<ManifestSite>), DiscoverError> {
    let manifest = RelPath::new(manifest_path).ok_or_else(|| DiscoverError::Manifest {
        file: manifest_path.to_owned(),
        format: ManifestFormat::Gemspec,
        message: "manifest path is not a normalized repo-relative path".to_owned(),
        span: None,
    })?;
    let (version, site) = if let Some(field) = &gemspec.version {
        if let Ok(value) = Version::parse(&field.text) {
            (
                Some(value),
                Some(ManifestSite {
                    file: manifest.clone(),
                    spans: vec![field.span],
                }),
            )
        } else {
            warnings.push(DiscoveryWarning {
                code: "non-canonical-version",
                subject: name.text.clone(),
                message: format!(
                    "version {:?} is a Gem::Version spelling the plan contract cannot render \
                     (semver is the plan contract's type); package treated as unpublishable \
                     and never rewritten",
                    field.text
                ),
            });
            (None, None)
        }
    } else if let Some(resolved) = external {
        if let Ok(value) = Version::parse(&resolved.value) {
            let file = RelPath::new(&resolved.file).ok_or_else(|| DiscoverError::Manifest {
                file: manifest_path.to_owned(),
                format: ManifestFormat::Gemspec,
                message: format!(
                    "the resolved version file path {:?} is not a normalized repo-relative path",
                    resolved.file
                ),
                span: None,
            })?;
            (
                Some(value),
                Some(ManifestSite {
                    file,
                    spans: vec![resolved.span],
                }),
            )
        } else {
            warnings.push(DiscoveryWarning {
                code: "non-canonical-version",
                subject: name.text.clone(),
                message: format!(
                    "version {:?} read from {} is a Gem::Version spelling the plan contract \
                     cannot render (semver is the plan contract's type); package treated as \
                     unpublishable and never rewritten",
                    resolved.value, resolved.file
                ),
            });
            (None, None)
        }
    } else if !gemspec.version_row_present {
        warnings.push(DiscoveryWarning {
            code: "no-version",
            subject: name.text.clone(),
            message: "no `version` attribute row; package treated as unpublished".to_owned(),
        });
        (None, None)
    } else {
        (None, None)
    };
    Ok((version, site))
}

/// A version read from an external file: the value text, the
/// repo-relative file, and the byte span of the literal inside it.
struct ResolvedVersion {
    value: String,
    file: String,
    span: halyard_core::package::Span,
}

/// Resolves a dynamic version expression through the gem's own files:
/// a constant path (`Rack::VERSION`) through a `version.rb` under the
/// gem root, or a local variable (`version`) through a `VERSION` file
/// at the gem root.
fn external_version(
    ctx: &DiscoverCtx,
    manifest_path: &str,
    gem_name: &str,
) -> Option<ResolvedVersion> {
    let bytes = ctx.file(manifest_path)?;
    let text = std::str::from_utf8(bytes).ok()?;
    let expression = version_expression(text)?;
    let root = dir_of(manifest_path);
    let prefix = if root.is_empty() {
        String::new()
    } else {
        format!("{root}/")
    };
    if expression.contains("::") {
        let wanted = expression;
        for path in version_file_candidates(text, &prefix, gem_name) {
            let Some(bytes) = ctx.file(&path) else {
                continue;
            };
            let Ok(text) = std::str::from_utf8(bytes) else {
                continue;
            };
            if let Some((value, span)) = constant_version_literal(text, &wanted) {
                return Some(ResolvedVersion {
                    value,
                    file: path,
                    span,
                });
            }
        }
        return None;
    }
    // A local-variable expression reads the gem's `VERSION` file.
    let version_file = format!("{prefix}VERSION");
    let bytes = ctx.file(&version_file)?;
    let text = std::str::from_utf8(bytes).ok()?;
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return None;
    }
    let leading = text.len() - text.trim_start().len();
    let span = halyard_core::package::Span {
        start: u32::try_from(leading).ok()?,
        end: u32::try_from(leading + trimmed.len()).ok()?,
    };
    Some(ResolvedVersion {
        value: trimmed.to_owned(),
        file: version_file,
        span,
    })
}

/// The files a constant-path version may live in, in proof order: the
/// gemspec's own `require_relative` targets ending in `version.rb`,
/// then the conventional `lib/<gem>/version.rb` — never an arbitrary
/// `version.rb` that happens to sort first under the gem root.
fn version_file_candidates(gemspec: &str, prefix: &str, gem_name: &str) -> Vec<String> {
    let mut candidates = Vec::new();
    for line in gemspec.lines() {
        let trimmed = line.trim();
        let Some(rest) = trimmed.strip_prefix("require_relative") else {
            continue;
        };
        let arg = rest.trim();
        let Some(quote) = arg.chars().next().filter(|c| *c == '\'' || *c == '"') else {
            continue;
        };
        let Some(end) = arg[quote.len_utf8()..].find(quote) else {
            continue;
        };
        let relative = arg
            .get(quote.len_utf8()..quote.len_utf8() + end)
            .unwrap_or_default();
        if !relative.ends_with("version") && !relative.ends_with("version.rb") {
            continue;
        }
        let mut path = format!("{prefix}{relative}");
        if !path.to_ascii_lowercase().ends_with(".rb") {
            path.push_str(".rb");
        }
        candidates.push(path);
    }
    let conventional = format!("{prefix}lib/{}/version.rb", gem_name.replace('-', "/"));
    if !candidates.contains(&conventional) {
        candidates.push(conventional);
    }
    candidates
}

/// The dynamic version expression of a gemspec source: a constant path
/// on a `spec.version = Rack::VERSION` row inside the
/// `Gem::Specification` block, or the identifier second positional
/// argument of `Gem::Specification.new 'sinatra', version`. Local
/// aliases (`version = Sinatra::Contrib::VERSION`,
/// `version = File.read(...'VERSION'...)`) are resolved through the
/// alias map; heredoc bodies and comments are skipped.
fn version_expression(text: &str) -> Option<String> {
    let mut locals: std::collections::BTreeMap<String, String> = std::collections::BTreeMap::new();
    let mut in_spec = false;
    let mut heredoc: Option<String> = None;
    let mut fallback: Option<String> = None;
    for line in text.lines() {
        let trimmed = line.trim();
        if let Some(terminator) = heredoc.as_deref() {
            if trimmed == terminator {
                heredoc = None;
            }
            continue;
        }
        if let Some(rest) = trimmed.strip_prefix('#') {
            let _ = rest;
            continue;
        }
        let code = strip_comment(trimmed);
        if let Some(start) = code.find("<<") {
            let raw = code.get(start + 2..).unwrap_or_default();
            let dash = raw.starts_with('~') || raw.starts_with('-');
            let after = raw.trim_start_matches(['~', '-']);
            let terminator: String = after
                .chars()
                .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
                .collect();
            let upper = terminator
                .chars()
                .next()
                .is_some_and(|c| c.is_ascii_uppercase());
            if !terminator.is_empty() && (dash || upper) {
                heredoc = Some(terminator);
            }
        }
        if let Some((lhs, rhs)) = code.split_once('=')
            && !rhs.starts_with('=')
        {
            let lhs = lhs.trim().trim_end_matches("||").trim();
            let is_ident = !lhs.is_empty()
                && lhs
                    .chars()
                    .next()
                    .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
                && lhs.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
            if is_ident {
                let rhs = rhs.trim();
                if is_constant_path(rhs) {
                    locals.insert(lhs.to_owned(), rhs.to_owned());
                } else if rhs.contains("File.read")
                    && (rhs.contains("'VERSION'") || rhs.contains("\"VERSION\""))
                {
                    locals.insert(lhs.to_owned(), "VERSION".to_owned());
                }
            }
        }
        if code.contains("Gem::Specification.new") {
            in_spec = true;
            if let Some((_, rest)) = code.split_once("Gem::Specification.new") {
                let arguments = rest.trim_start().strip_prefix('(').unwrap_or(rest);
                if let Some((first, rest)) = top_level_arg(arguments)
                    && !first.is_empty()
                {
                    let rest = rest.trim_start();
                    let word: String = rest
                        .chars()
                        .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
                        .collect();
                    let after = rest.get(word.len()..).unwrap_or_default().trim_start();
                    let ends_argument = after.is_empty()
                        || after.starts_with("do")
                        || after.starts_with('{')
                        || after.starts_with('|')
                        || after.starts_with(')');
                    if !word.is_empty()
                        && ends_argument
                        && let Some(mapped) = locals.get(&word)
                    {
                        fallback = Some(mapped.clone());
                    }
                }
            }
        }
        if in_spec
            && let Some((lhs, rhs)) = code.split_once(".version")
            && lhs.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
            && !lhs.is_empty()
            && let Some(rhs) = rhs.trim_start().strip_prefix('=')
            && !rhs.starts_with("==")
        {
            let expression = rhs.trim();
            if let Some(mapped) = locals.get(expression) {
                return Some(mapped.clone());
            }
            if expression.contains("::") && is_constant_path(expression) {
                return Some(expression.trim_start_matches("::").to_owned());
            }
        }
    }
    fallback
}

/// Whether `text` is a plain Ruby constant path (`Rack::VERSION`,
/// `Sinatra::Contrib::VERSION`).
fn is_constant_path(text: &str) -> bool {
    let text = text.trim_start_matches("::");
    !text.is_empty()
        && text
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == ':')
        && text.split("::").all(|segment| {
            !segment.is_empty()
                && segment
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || c == '_')
        })
}

/// The first argument of an argument list (up to the top-level comma),
/// plus the remainder after that comma.
fn top_level_arg(text: &str) -> Option<(String, &str)> {
    let mut depth = 0usize;
    let mut quote: Option<char> = None;
    for (index, ch) in text.char_indices() {
        if let Some(active) = quote {
            if ch == active {
                quote = None;
            }
            continue;
        }
        if ch == '\'' || ch == '"' {
            quote = Some(ch);
        } else if matches!(ch, '(' | '[' | '{') {
            depth += 1;
        } else if matches!(ch, ')' | ']' | '}') {
            if depth == 0 {
                return None;
            }
            depth -= 1;
        } else if ch == ',' && depth == 0 {
            return Some((text[..index].trim().to_owned(), &text[index + 1..]));
        }
    }
    None
}

/// The line with a trailing `# comment` removed (quotes respected).
fn strip_comment(line: &str) -> &str {
    let mut quote: Option<char> = None;
    for (index, ch) in line.char_indices() {
        if let Some(active) = quote {
            if ch == active {
                quote = None;
            }
            continue;
        }
        if ch == '\'' || ch == '"' {
            quote = Some(ch);
        } else if ch == '#' {
            return line[..index].trim_end();
        }
    }
    line
}

/// Finds the literal assigned to `wanted` (a fully qualified constant
/// path such as `Rack::VERSION`) in a `version.rb` text: `module Name`
/// nesting builds the qualified name and `VERSION = "literal"`
/// assignments capture the inner-byte span. Anything more complex
/// (interpolation, a computed value) is not a literal.
fn constant_version_literal(
    text: &str,
    wanted: &str,
) -> Option<(String, halyard_core::package::Span)> {
    // `Some(name)` frames are `module`/`class` wrappers (they build the
    // qualified constant path); `None` frames are any other `end`-closed
    // construct (`def`, `if`, blocks), so a `def` never pops a module.
    let mut stack: Vec<Option<String>> = Vec::new();
    let mut offset = 0usize;
    for line in text.split_inclusive('\n') {
        let trimmed = line.trim();
        let leading = line.len() - line.trim_start().len();
        let code = strip_comment(trimmed);
        if let Some(rest) = code
            .strip_prefix("module ")
            .or_else(|| code.strip_prefix("class "))
        {
            let name = rest
                .split_whitespace()
                .next()
                .unwrap_or_default()
                .trim_end_matches(';');
            stack.push((!name.is_empty()).then(|| name.to_owned()));
        } else if code == "end" || code.starts_with("end ") || code.starts_with("end;") {
            stack.pop();
        } else if code.starts_with("def ")
            || code.starts_with("if ")
            || code.starts_with("unless ")
            || code.starts_with("while ")
            || code.starts_with("until ")
            || code.starts_with("case ")
            || code == "begin"
            || code.ends_with(" do")
            || code.contains(" do |")
        {
            stack.push(None);
        } else if let Some(rest) = code.strip_prefix("VERSION")
            && rest.trim_start().starts_with('=')
            && !rest.trim_start().starts_with("==")
            && let Some(eq) = code.find('=')
        {
            let after = code.get(eq + 1..).unwrap_or_default().trim_start();
            let quote = after.chars().next()?;
            if quote != '"' && quote != '\'' {
                offset += line.len();
                continue;
            }
            let end = after[quote.len_utf8()..].find(quote)?;
            let literal = after.get(quote.len_utf8()..quote.len_utf8() + end)?;
            let tail = after
                .get(quote.len_utf8() + end + 1..)
                .unwrap_or_default()
                .trim();
            let plain = tail.is_empty() || tail == ".freeze";
            let modules: Vec<&str> = stack.iter().filter_map(|frame| frame.as_deref()).collect();
            let path = if modules.is_empty() {
                "VERSION".to_owned()
            } else {
                format!("{}::VERSION", modules.join("::"))
            };
            if path == wanted && plain && !literal.contains("#{") {
                let value_at = offset + leading + (code.len() - after.len()) + quote.len_utf8();
                let span = halyard_core::package::Span {
                    start: u32::try_from(value_at).ok()?,
                    end: u32::try_from(value_at + literal.len()).ok()?,
                };
                return Some((literal.to_owned(), span));
            }
        }
        offset += line.len();
    }
    None
}

/// Converts one `add_*` row (a name matching another discovered gemspec
/// is the proven-internal edge; the gem's own name never self-edges —
/// the requirement resolves against the published artifact).
fn dep_row(
    dep: &grammar::GemDep,
    kind: DepKind,
    manifest: &RelPath,
    owner: &grammar::ValueField,
    names: &std::collections::BTreeSet<String>,
) -> RawDep {
    let internal = dep.name != owner.text && names.contains(&dep.name);
    let raw: Vec<String> = dep
        .requirements
        .iter()
        .map(|requirement| requirement.text.clone())
        .collect();
    let spans: Vec<halyard_core::package::Span> = dep
        .requirements
        .iter()
        .map(|requirement| requirement.span)
        .collect();
    let joined = raw.join(", ");
    RawDep {
        name: dep.name.clone(),
        // `add_development_dependency` is the dev edge (*"Development
        // dependencies aren't installed by default"* — dev edges don't
        // force cascades by default, §6.3); the runtime forms are
        // normal edges.
        kind,
        req: ReqSpec::Other {
            raw: joined.clone().into(),
        },
        site: ManifestSite {
            file: manifest.clone(),
            spans,
        },
        raw: joined.into(),
        internal,
    }
}
