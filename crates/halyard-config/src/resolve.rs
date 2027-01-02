//! Layered resolution (§16.4): built-in defaults < `halyard.toml` <
//! `package.metadata.halyard` / `package.json#halyard` < env `HALYARD_*`
//! < CLI flags, plus the `config_hash` that feeds the cache key (§8.7).
//!
//! Merging is deterministic: scalar sections override per-key from the
//! higher layer; `[[package]]`/`[[link]]` tables concatenate low→high
//! (later entries win when both match a package); `[commits.types]`
//! entries overlay the built-in mapping.

use std::collections::BTreeMap;

use serde::Serialize;

use crate::error::ConfigError;
use crate::model::{
    BumpLevel, CascadePolicy, ChangelogCfg, CommitMode, ForgeCfg, ForgeKind, HalyardConfig,
    MergePolicy, NpmAccess, PackageOverride, PublishCfg, RepoCfg, VersionPolicy,
};
use halyard_core::TagTemplate;

/// One resolution layer, ordered low → high.
#[derive(Clone, Debug)]
pub enum Layer {
    /// Built-in defaults (§16.4). Always the bottom layer; passing it is
    /// optional and idempotent.
    Defaults,
    /// A `halyard.toml` (repo root or `.config/halyard.toml`).
    File(HalyardConfig),
    /// `package.metadata.halyard` / `package.json#halyard`.
    PackageMetadata(HalyardConfig),
    /// `HALYARD_*` environment variables, materialized through
    /// [`env_layer`] (tests inject via [`env_layer_from`]).
    Env(HalyardConfig),
    /// CLI flags mapped into config values (M1.10).
    Cli(HalyardConfig),
}

/// Resolved tag style: `auto` (single-package `v{version}`, monorepo
/// `{name}-v{version}`) or a validated template (appendix A.3).
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub enum TagStyleSetting {
    /// Auto-detect per workspace shape.
    Auto,
    /// An explicit template.
    Template(TagTemplate),
}

/// The fully resolved configuration (every default materialized; no
/// `Option` wrapping except where "unset" is semantic, e.g.
/// `base_branch = auto`).
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct ResolvedConfig {
    /// Base branch; `None` = auto (the remote HEAD).
    pub base_branch: Option<String>,
    /// Tag naming.
    pub tag_style: TagStyleSetting,
    /// Workspace versioning policy (§5.4).
    pub policy: VersionPolicy,
    /// Pre-1.0 breaking remap (§10.2).
    pub pre_major_breaking: BumpLevel,
    /// Pre-1.0 feat remap (§10.2).
    pub pre_major_feat: BumpLevel,
    /// Cascade policy (§10.4).
    pub cascade: CascadePolicy,
    /// Prerelease channel (§10.3, ADR-0025); `None` plans stable
    /// releases. Validated at resolve time, so `plan_config` cannot fail.
    pub prerelease_channel: Option<halyard_core::bump::PrereleaseChannel>,
    /// Branch-bound channels (§10.3, ADR-0025): branch name → validated
    /// channel. `channel_for_branch` resolves the effective channel.
    pub channel_branches: BTreeMap<String, halyard_core::bump::PrereleaseChannel>,
    /// Per-package channel overrides (§10.3, ADR-0026): package name →
    /// validated channel, from the `[[package]] channel` entries merged
    /// low→high (later entries win when both match a package). The
    /// override is the most explicit policy: it wins over the default
    /// and the branch bindings inside the planner.
    pub package_channels: BTreeMap<String, halyard_core::bump::PrereleaseChannel>,
    /// Maintenance-line pins (§10.3, ADR-0027): branch name → the line
    /// it pins, validated at resolve time into the documented grammar.
    pub maintenance_lines: BTreeMap<String, halyard_core::planner::MaintenanceLine>,
    /// The branch-resolved maintenance line (§10.3, ADR-0027); the
    /// shell fills it from [`Self::maintenance_line_for`] before the
    /// §8.7 cache key is computed. `None` = an unpinned branch plans
    /// free.
    pub maintenance_line: Option<halyard_core::planner::MaintenanceLine>,
    /// Commit type → bump map (built-ins overlaid by config).
    pub commit_types: BTreeMap<String, BumpLevel>,
    /// Merge-commit diffing policy (§8.5).
    pub merge_policy: MergePolicy,
    /// Walk bound for packages with no release base (§8.3).
    pub initial_max_commits: u32,
    /// Changelog style name or template path (§9.4).
    pub changelog_style: Option<String>,
    /// Commit types hidden from notes.
    pub changelog_hidden_types: Vec<String>,
    /// Master publish switch (opt-in, invariant I7).
    pub publish_enabled: bool,
    /// Cargo registry (§13).
    pub publish_cargo_registry: String,
    /// crates.io index visibility wait (§13).
    pub publish_cargo_wait_for_index: String,
    /// npm access level; `None` = unset — the spawned tool's own
    /// posture governs (ADR-0033: `--access` is passed only on an
    /// explicit value, never a guessed default).
    pub publish_npm_access: Option<NpmAccess>,
    /// npm provenance attestations (§13 item 6); `None` = unset — under
    /// trusted publishing the tool decides (ADR-0033: `--provenance` on
    /// an explicit `true`, `--no-provenance` on an explicit `false`,
    /// no flag when unset).
    pub publish_npm_provenance: Option<bool>,
    /// Forge adapter (invariant I9).
    pub forge_kind: ForgeKind,
    /// Release-branch commit mode (§11.5).
    pub forge_commit_mode: CommitMode,
    /// Per-package overrides, low→high.
    pub packages: Vec<PackageOverride>,
    /// Explicit polyglot links (§6.5), low→high.
    pub links: Vec<crate::model::LinkCfg>,
    /// The config-declared `generic` packages (M8 ADR-0062), validated
    /// into the discovery specs (the pattern compiles and carries
    /// exactly one named `version` capture group; names and files are
    /// unique).
    pub generic: Vec<halyard_core::discover::GenericFileSpec>,
    /// Release gates as code (M12 step 1, ADR-0068): the validated
    /// `[[policy]]` gates, in configuration order.
    pub policy_gates: Vec<halyard_core::policy::PolicyGate>,
}

impl ResolvedConfig {
    /// The built-in defaults as a `ResolvedConfig` (§16.4).
    pub fn default_values() -> Result<Self, ConfigError> {
        resolve(&[Layer::Defaults])
    }

    /// The maintenance line pinned for `branch` (ADR-0027): the entry
    /// naming the branch, `None` when the branch is unpinned (or HEAD
    /// is detached/unborn). Pure — the caller owns the branch lookup.
    pub fn maintenance_line_for(
        &self,
        branch: Option<&str>,
    ) -> Option<halyard_core::planner::MaintenanceLine> {
        let line = branch.and_then(|name| self.maintenance_lines.get(name));
        line.copied()
    }

    /// The effective §10.3 channel for the checked-out branch
    /// (ADR-0025): a branch binding wins over the unbound `channel`
    /// default; a detached or unborn HEAD (`None`) plans with the
    /// default. Pure — the caller owns the branch lookup.
    pub fn channel_for_branch(
        &self,
        branch: Option<&str>,
    ) -> Option<halyard_core::bump::PrereleaseChannel> {
        let bound = branch.and_then(|name| self.channel_branches.get(name));
        bound.cloned().or_else(|| self.prerelease_channel.clone())
    }

    /// Maps the resolved configuration onto the planner's pure knob set
    /// (ADR-0007): the conversion is total and deterministic — every
    /// planning decision stays a function of the resolved values.
    pub fn plan_config(&self) -> halyard_core::planner::PlanConfig {
        let tag_template = match &self.tag_style {
            // `auto` stays with the planner: single-package `v{version}`,
            // monorepo `{name}-v{version}` (appendix A.3).
            TagStyleSetting::Auto => None,
            TagStyleSetting::Template(t) => Some(t.clone()),
        };
        let group_mode = match self.policy {
            VersionPolicy::Independent => halyard_core::planner::GroupMode::Independent,
            VersionPolicy::Fixed => halyard_core::planner::GroupMode::Fixed,
            VersionPolicy::Linked => halyard_core::planner::GroupMode::Linked,
        };
        let cascade = match self.cascade {
            CascadePolicy::Always => halyard_core::planner::CascadeMode::Always,
            CascadePolicy::WhenUnsatisfied => halyard_core::planner::CascadeMode::WhenUnsatisfied,
            CascadePolicy::Never => halyard_core::planner::CascadeMode::Never,
        };
        // The channel was validated at resolve time; the map is total.
        let prerelease_channel = self.prerelease_channel.clone();
        // Per-package overrides validated at resolve time; the map rides
        // the planner's knob set (ADR-0026) next to the default.
        let package_channels = self.package_channels.clone();
        let commit_types = self
            .commit_types
            .iter()
            .map(|(kind, level)| (kind.clone(), bump_of(*level)))
            .collect();
        // `[[package]] release = false` overrides matched by exact name
        // (path-glob overrides refine the include filter, not release).
        let release_disabled = self
            .packages
            .iter()
            .filter(|o| o.release == Some(false))
            .filter_map(|o| o.name.clone())
            .collect();
        halyard_core::planner::PlanConfig {
            base_branch: self.base_branch.clone(),
            tag_template,
            group_mode,
            pre_major: halyard_core::bump::PreMajorPolicy {
                breaking: bump_of(self.pre_major_breaking),
                feat: bump_of(self.pre_major_feat),
            },
            cascade,
            commit_types,
            upper_bound_policy: halyard_core::rewrite::UpperBoundPolicy::Widen,
            changelog_hidden_types: self.changelog_hidden_types.iter().cloned().collect(),
            publish_enabled: self.publish_enabled,
            publish_cargo_registry: self.publish_cargo_registry.clone(),
            publish_npm_registry: "npm".to_owned(),
            publish_npm_access: self.publish_npm_access.map(|level| match level {
                NpmAccess::Public => "public".to_owned(),
                NpmAccess::Restricted => "restricted".to_owned(),
            }),
            publish_npm_provenance: self.publish_npm_provenance,
            release_disabled,
            prerelease_channel,
            package_channels,
            maintenance_line: self.maintenance_line,
        }
    }
}

/// `BumpLevel` → wire [`Bump`](halyard_core::Bump) (`none` disables a
/// mapping, which is `Bump::None` in the planner's algebra).
fn bump_of(level: BumpLevel) -> halyard_core::Bump {
    match level {
        BumpLevel::None => halyard_core::Bump::None,
        BumpLevel::Patch => halyard_core::Bump::Patch,
        BumpLevel::Minor => halyard_core::Bump::Minor,
        BumpLevel::Major => halyard_core::Bump::Major,
    }
}

/// The built-in `[commits.types]` mapping (§10.1).
fn default_commit_types() -> BTreeMap<String, BumpLevel> {
    let mut map = BTreeMap::new();
    map.insert("feat".to_owned(), BumpLevel::Minor);
    map.insert("fix".to_owned(), BumpLevel::Patch);
    map.insert("perf".to_owned(), BumpLevel::Patch);
    map
}

/// The built-in hidden changelog types (§16.4).
fn default_hidden_types() -> Vec<String> {
    ["chore", "docs", "ci", "test", "style"]
        .iter()
        .map(|t| (*t).to_owned())
        .collect()
}

/// Resolves the layers low → high into a [`ResolvedConfig`].
pub fn resolve(layers: &[Layer]) -> Result<ResolvedConfig, ConfigError> {
    let mut effective = HalyardConfig::default();
    for layer in layers {
        let config = match layer {
            Layer::Defaults => HalyardConfig::default(),
            Layer::File(config)
            | Layer::PackageMetadata(config)
            | Layer::Cli(config)
            | Layer::Env(config) => config.clone(),
        };
        merge_into(&mut effective, config);
    }
    materialize(effective)
}

/// Merges `higher` on top of `lower` (in place, §16.4 layering).
fn merge_into(lower: &mut HalyardConfig, higher: HalyardConfig) {
    merge_repo(lower, higher.repo);
    merge_versioning(lower, higher.versioning);
    merge_commits(lower, higher.commits);
    merge_changelog(lower, higher.changelog);
    merge_publish(lower, higher.publish);
    merge_forge(lower, higher.forge.as_ref());
    // Tables concatenate low → high.
    lower.package.extend(higher.package);
    lower.link.extend(higher.link);
    lower.generic.extend(higher.generic);
    lower.policy.extend(higher.policy);
}

/// Merges the `[repo]` section.
fn merge_repo(lower: &mut HalyardConfig, repo: Option<crate::model::RepoCfg>) {
    let Some(RepoCfg {
        base_branch,
        tag_style,
    }) = repo
    else {
        return;
    };
    if base_branch.is_none() && tag_style.is_none() {
        return;
    }
    let slot = lower.repo.get_or_insert_with(RepoCfg::default);
    if base_branch.is_some() {
        slot.base_branch = base_branch;
    }
    if tag_style.is_some() {
        slot.tag_style = tag_style;
    }
}

/// Merges the `[versioning]` section (incl. nested `pre_major`).
fn merge_versioning(lower: &mut HalyardConfig, versioning: Option<crate::model::VersioningCfg>) {
    let Some(higher) = versioning else {
        return;
    };
    let slot = lower.versioning.get_or_insert_with(Default::default);
    if higher.policy.is_some() {
        slot.policy = higher.policy;
    }
    if higher.cascade.is_some() {
        slot.cascade = higher.cascade;
    }
    if higher.channel.is_some() {
        slot.channel = higher.channel;
    }
    if let Some(bindings) = higher.channel_branches {
        // Per-key overlay: a higher layer's binding replaces its branch,
        // untouched branches keep the lower layer's binding.
        let slot_bindings = slot.channel_branches.get_or_insert_with(BTreeMap::new);
        for (branch, channel) in bindings {
            slot_bindings.insert(branch, channel);
        }
    }
    if let Some(entries) = higher.maintenance_branches {
        // Per-key overlay too: the entry string IS the branch name, so
        // dedupe-by-entry is the union with the higher layer winning.
        let slot_entries = slot.maintenance_branches.get_or_insert_with(Vec::new);
        for entry in entries {
            if !slot_entries.contains(&entry) {
                slot_entries.push(entry);
            }
        }
    }
    let pm = higher.pre_major.unwrap_or_default();
    if pm.breaking.is_none() && pm.feat.is_none() {
        return;
    }
    let pre_major = slot.pre_major.get_or_insert_with(Default::default);
    if pm.breaking.is_some() {
        pre_major.breaking = pm.breaking;
    }
    if pm.feat.is_some() {
        pre_major.feat = pm.feat;
    }
}

/// Merges the `[commits]` section (`types` overlay the existing map).
fn merge_commits(lower: &mut HalyardConfig, commits: Option<crate::model::CommitsCfg>) {
    let Some(higher) = commits else {
        return;
    };
    let slot = lower.commits.get_or_insert_with(Default::default);
    if let Some(types) = higher.types {
        let merged = slot.types.get_or_insert_with(BTreeMap::new);
        for (kind, level) in types {
            merged.insert(kind, level);
        }
    }
    if higher.merge_policy.is_some() {
        slot.merge_policy = higher.merge_policy;
    }
    if let Some(initial) = higher.initial_release {
        let target = slot.initial_release.get_or_insert_with(Default::default);
        if initial.max_commits.is_some() {
            target.max_commits = initial.max_commits;
        }
    }
}

/// Merges the `[changelog]` section.
fn merge_changelog(lower: &mut HalyardConfig, changelog: Option<ChangelogCfg>) {
    let Some(ChangelogCfg {
        style,
        hidden_types,
    }) = changelog
    else {
        return;
    };
    let slot = lower.changelog.get_or_insert_with(Default::default);
    if style.is_some() {
        slot.style = style;
    }
    if hidden_types.is_some() {
        slot.hidden_types = hidden_types;
    }
}

/// Merges the `[publish]` section (incl. `cargo`/`npm` subsections).
fn merge_publish(lower: &mut HalyardConfig, publish: Option<PublishCfg>) {
    let Some(PublishCfg {
        enabled,
        cargo,
        npm,
    }) = publish
    else {
        return;
    };
    let slot = lower.publish.get_or_insert_with(Default::default);
    if enabled.is_some() {
        slot.enabled = enabled;
    }
    if let Some(cargo) = cargo {
        let target = slot.cargo.get_or_insert_with(Default::default);
        if cargo.registry.is_some() {
            target.registry = cargo.registry;
        }
        if cargo.wait_for_index.is_some() {
            target.wait_for_index = cargo.wait_for_index;
        }
    }
    if let Some(npm) = npm {
        let target = slot.npm.get_or_insert_with(Default::default);
        if npm.access.is_some() {
            target.access = npm.access;
        }
        if npm.provenance.is_some() {
            target.provenance = npm.provenance;
        }
    }
}

/// Merges the `[forge]` section.
fn merge_forge(lower: &mut HalyardConfig, forge: Option<&ForgeCfg>) {
    let Some(ForgeCfg { kind, commit_mode }) = forge else {
        return;
    };
    let slot = lower.forge.get_or_insert_with(Default::default);
    if kind.is_some() {
        slot.kind = *kind;
    }
    if commit_mode.is_some() {
        slot.commit_mode = *commit_mode;
    }
}

/// Validates the `[[package]] channel` overrides (§10.3, ADR-0026) into
/// the name-keyed map: the same grammar as the repo-wide key, the
/// package named on failure, a name-less (path-glob) override refused —
/// it cannot carry a train, so it fails closed instead of guessing.
/// Validates the `[versioning].maintenance_branches` entries (§10.3,
/// ADR-0027) into the branch-keyed map: each entry must parse as
/// `MAJOR.x` or `MAJOR.MINOR.x`; anything else fails closed naming the
/// entry.
fn maintenance_lines_of(
    versioning: &crate::model::VersioningCfg,
) -> Result<BTreeMap<String, halyard_core::planner::MaintenanceLine>, ConfigError> {
    versioning
        .maintenance_branches
        .iter()
        .flatten()
        .map(|entry| {
            let line = halyard_core::planner::MaintenanceLine::parse(entry).ok_or_else(|| {
                ConfigError::MaintenanceLine {
                    value: entry.clone(),
                    reason: "not a `MAJOR.x` or `MAJOR.MINOR.x` line".to_owned(),
                }
            })?;
            Ok((entry.clone(), line))
        })
        .collect()
}

fn package_channels_of(
    packages: &[PackageOverride],
) -> Result<BTreeMap<String, halyard_core::bump::PrereleaseChannel>, ConfigError> {
    packages
        .iter()
        .filter_map(|entry| entry.channel.as_deref().map(|raw| (entry, raw)))
        .map(|(entry, raw)| {
            let Some(name) = entry.name.as_deref() else {
                return Err(ConfigError::Channel {
                    value: raw.to_owned(),
                    reason: "a `[[package]] channel` override requires a package `name` \
                             (path-glob overrides refine the include/exclude filters)"
                        .to_owned(),
                });
            };
            let channel = halyard_core::bump::PrereleaseChannel::new(raw).ok_or_else(|| {
                ConfigError::Channel {
                    value: raw.to_owned(),
                    reason: format!(
                        "the `{name}` package override is not a single semver identifier"
                    ),
                }
            })?;
            Ok((name.to_owned(), channel))
        })
        .collect()
}

/// Materializes the effective config against the built-in defaults.
fn materialize(effective: HalyardConfig) -> Result<ResolvedConfig, ConfigError> {
    let repo = effective.repo.unwrap_or_default();
    let tag_style = match repo.tag_style.as_ref().map(|t| t.0.as_str()) {
        None | Some("auto") => TagStyleSetting::Auto,
        Some(template) => TagTemplate::parse(template)
            .map(TagStyleSetting::Template)
            .map_err(|error| ConfigError::TagStyle {
                value: template.to_owned(),
                reason: error.to_string(),
            })?,
    };
    let versioning = effective.versioning.unwrap_or_default();
    // Maintenance-line pins (§10.3, ADR-0027): each entry names the
    // branch and the line it pins; a non-parsing entry is
    // `E-CFG-MAINTENANCE` naming the entry. Extracted before any
    // `versioning` field moves so the borrow stays clean.
    let maintenance_lines = maintenance_lines_of(&versioning)?;
    let maintenance_line: Option<halyard_core::planner::MaintenanceLine> = None;
    let pre_major = versioning.pre_major.unwrap_or_default();
    let prerelease_channel = versioning
        .channel
        .as_deref()
        .map(|raw| {
            halyard_core::bump::PrereleaseChannel::new(raw).ok_or_else(|| ConfigError::Channel {
                value: raw.to_owned(),
                reason: "not a single semver identifier".to_owned(),
            })
        })
        .transpose()?;
    let channel_branches = versioning
        .channel_branches
        .unwrap_or_default()
        .into_iter()
        .map(|(branch, raw)| {
            let channel = halyard_core::bump::PrereleaseChannel::new(&raw).ok_or_else(|| {
                ConfigError::Channel {
                    value: raw.clone(),
                    reason: format!(
                        "the `{branch}` branch binding is not a single semver identifier"
                    ),
                }
            })?;
            Ok((branch, channel))
        })
        .collect::<Result<BTreeMap<_, _>, ConfigError>>()?;
    // Per-package channel overrides (§10.3, ADR-0026): validated exactly
    // like the repo-wide key; entries land in merge order, so a later
    // `[[package]]` entry wins when both match the same package.
    let package_channels = package_channels_of(&effective.package)?;
    let commits = effective.commits.unwrap_or_default();
    let mut commit_types = default_commit_types();
    for (kind, level) in commits.types.unwrap_or_default() {
        commit_types.insert(kind, level);
    }
    let initial_max_commits = commits
        .initial_release
        .and_then(|i| i.max_commits)
        .unwrap_or(10_000);
    let changelog = effective.changelog.unwrap_or_default();
    let publish = effective.publish.unwrap_or_default();
    let cargo = publish.cargo.unwrap_or_default();
    let npm = publish.npm.unwrap_or_default();
    let forge = effective.forge.unwrap_or_default();

    Ok(ResolvedConfig {
        base_branch: repo.base_branch,
        tag_style,
        policy: versioning.policy.unwrap_or(VersionPolicy::Independent),
        pre_major_breaking: pre_major.breaking.unwrap_or(BumpLevel::Minor),
        pre_major_feat: pre_major.feat.unwrap_or(BumpLevel::Patch),
        cascade: versioning.cascade.unwrap_or(CascadePolicy::WhenUnsatisfied),
        prerelease_channel,
        channel_branches,
        package_channels,
        maintenance_lines,
        maintenance_line,
        commit_types,
        merge_policy: commits.merge_policy.unwrap_or(MergePolicy::FirstParent),
        initial_max_commits,
        changelog_style: changelog.style,
        changelog_hidden_types: changelog.hidden_types.unwrap_or_else(default_hidden_types),
        publish_enabled: publish.enabled.unwrap_or(false),
        publish_cargo_registry: cargo.registry.unwrap_or_else(|| "crates.io".to_owned()),
        publish_cargo_wait_for_index: cargo.wait_for_index.unwrap_or_else(|| "90s".to_owned()),
        publish_npm_access: npm.access,
        publish_npm_provenance: npm.provenance,
        forge_kind: forge.kind.unwrap_or(ForgeKind::Github),
        forge_commit_mode: forge.commit_mode.unwrap_or(CommitMode::Auto),
        packages: effective.package,
        links: effective.link,
        generic: generic_specs_of(&effective.generic)?,
        policy_gates: policy_gates_of(&effective.policy)?,
    })
}

/// Validates the `[[generic]]` entries (M8 ADR-0062) into the discovery
/// specs the shell feeds [`halyard_core::discover::DiscoverInput`]. The
/// grammar (the VERIFIED prior art in
/// `docs/research/generic-version-files.md` §1.1/§4): the pattern
/// compiles under the `regex` crate's syntax and carries **exactly one
/// capture group, named `version`** — unnamed groups refuse (ambiguous
/// intent; the error names the `(?<version>…)` spelling), and the
/// leftmost match is the version row. The file must be a normalized
/// repo-relative path; names and files are unique across entries (a
/// shared file would aim two packages' edits at one span).
fn generic_specs_of(
    entries: &[crate::model::GenericCfg],
) -> Result<Vec<halyard_core::discover::GenericFileSpec>, ConfigError> {
    use std::collections::BTreeSet;
    let mut names: BTreeSet<&str> = BTreeSet::new();
    let mut files: BTreeSet<&str> = BTreeSet::new();
    entries
        .iter()
        .map(|entry| {
            let label = if entry.name.trim().is_empty() {
                entry.file.clone()
            } else {
                entry.name.clone()
            };
            if entry.name.trim().is_empty() {
                return Err(ConfigError::Generic {
                    entry: label,
                    reason: "the package `name` must not be empty".to_owned(),
                });
            }
            if entry.file.is_empty() || halyard_core::package::RelPath::new(&entry.file).is_none() {
                return Err(ConfigError::Generic {
                    entry: label,
                    reason: format!(
                        "the version `file` {:?} is not a normalized repo-relative path",
                        entry.file
                    ),
                });
            }
            let compiled =
                regex::Regex::new(&entry.pattern).map_err(|error| ConfigError::Generic {
                    entry: label.clone(),
                    reason: format!("the `pattern` does not compile: {error}"),
                })?;
            let groups: Vec<Option<&str>> = compiled.capture_names().skip(1).collect();
            if groups.len() != 1 || groups.first() != Some(&Some("version")) {
                return Err(ConfigError::Generic {
                    entry: label.clone(),
                    reason: format!(
                        "the `pattern` must carry exactly one capture group named `version` \
                         (spelled `(?<version>…)`); it carries {} capture group(s)",
                        groups.len()
                    ),
                });
            }
            if !names.insert(entry.name.as_str()) {
                return Err(ConfigError::Generic {
                    entry: label.clone(),
                    reason: format!(
                        "the package name {:?} is declared more than once",
                        entry.name
                    ),
                });
            }
            if !files.insert(entry.file.as_str()) {
                return Err(ConfigError::Generic {
                    entry: label,
                    reason: format!(
                        "the version file {:?} is declared more than once — two packages \
                         cannot share one edit site",
                        entry.file
                    ),
                });
            }
            Ok(halyard_core::discover::GenericFileSpec {
                name: entry.name.clone(),
                file: entry.file.clone(),
                pattern: entry.pattern.clone(),
            })
        })
        .collect()
}

/// The documented `HALYARD_*` environment mapping (§16.4 layer 4):
/// `HALYARD_BASE_BRANCH`, `HALYARD_TAG_STYLE`, `HALYARD_CASCADE`,
/// `HALYARD_POLICY`. Unset variables are skipped.
pub fn env_layer() -> Result<HalyardConfig, ConfigError> {
    env_layer_from(&|var| std::env::var(var).ok())
}

/// [`env_layer`] with an injectable lookup (deterministic tests; no
/// process-environment access in tests).
pub fn env_layer_from(
    lookup: &dyn Fn(&str) -> Option<String>,
) -> Result<HalyardConfig, ConfigError> {
    let mut config = HalyardConfig::default();
    let mut repo = RepoCfg::default();
    if let Some(value) = lookup("HALYARD_BASE_BRANCH") {
        repo.base_branch = Some(value);
    }
    if let Some(value) = lookup("HALYARD_TAG_STYLE") {
        repo.tag_style = Some(crate::model::TagStyle(value));
    }
    if repo.base_branch.is_some() || repo.tag_style.is_some() {
        config.repo = Some(repo);
    }
    if let Some(value) = lookup("HALYARD_CASCADE") {
        let cascade = match value.as_str() {
            "always" => CascadePolicy::Always,
            "when-unsatisfied" => CascadePolicy::WhenUnsatisfied,
            "never" => CascadePolicy::Never,
            other => {
                return Err(ConfigError::Env {
                    var: "HALYARD_CASCADE".to_owned(),
                    message: format!(
                        "{other:?} is not one of `always`, `when-unsatisfied`, `never`"
                    ),
                });
            }
        };
        let slot = config.versioning.get_or_insert_with(Default::default);
        slot.cascade = Some(cascade);
    }
    if let Some(value) = lookup("HALYARD_POLICY") {
        let policy = match value.as_str() {
            "independent" => VersionPolicy::Independent,
            "fixed" => VersionPolicy::Fixed,
            "linked" => VersionPolicy::Linked,
            other => {
                return Err(ConfigError::Env {
                    var: "HALYARD_POLICY".to_owned(),
                    message: format!("{other:?} is not one of `independent`, `fixed`, `linked`"),
                });
            }
        };
        let slot = config.versioning.get_or_insert_with(Default::default);
        slot.policy = Some(policy);
    }
    Ok(config)
}

/// blake3 over the canonical JSON of the resolved config (§8.7
/// `config_hash`; canonical form per [`halyard_core::canonical_json`]).
pub fn config_hash(resolved: &ResolvedConfig) -> String {
    let value = serde_json::to_value(resolved).unwrap_or(serde_json::Value::Null);
    format!(
        "blake3:{}",
        halyard_core::blake3_hex(halyard_core::canonical_json(&value).as_bytes())
    )
}

/// Validates the `[[policy]]` entries (M12 step 1, ADR-0068) into the
/// engine's [`halyard_core::policy::PolicyGate`] list. Fail-closed: a
/// gate the evaluator could misread never resolves.
fn policy_gates_of(
    entries: &[crate::model::PolicyCfg],
) -> Result<Vec<halyard_core::policy::PolicyGate>, ConfigError> {
    use halyard_core::policy::PolicyGate;
    let mut seen: std::collections::BTreeSet<String> = std::collections::BTreeSet::new();
    let mut codeowners_file: Option<String> = None;
    let mut gates = Vec::with_capacity(entries.len());
    for (index, entry) in entries.iter().enumerate() {
        let label = entry
            .id
            .clone()
            .filter(|id| !id.trim().is_empty())
            .unwrap_or_else(|| format!("policy[{index}]"));
        let Some(id) = entry
            .id
            .as_deref()
            .map(str::trim)
            .filter(|id| !id.is_empty())
        else {
            return Err(policy_fail(&label, "`id` is required"));
        };
        if id.contains(char::is_whitespace) {
            return Err(policy_fail(&label, "`id` must not contain whitespace"));
        }
        if !seen.insert(id.to_owned()) {
            return Err(policy_fail(&label, "duplicate `id`"));
        }
        let kind = policy_kind_of(entry, &label)?;
        if let halyard_core::policy::GateKind::Codeowners {
            file: Some(file), ..
        } = &kind
        {
            if let Some(previous) = codeowners_file
                .as_deref()
                .filter(|previous| *previous != file)
            {
                return Err(policy_fail(
                    &label,
                    &format!(
                        "`file` names {file:?} but another codeowners gate names \
                         {previous:?} — one CODEOWNERS document governs a repository"
                    ),
                ));
            }
            codeowners_file = Some(file.clone());
        }
        gates.push(PolicyGate {
            id: id.to_owned(),
            kind,
        });
    }
    Ok(gates)
}

/// One `[[policy]]` entry's error, labelled with its id (or its index
/// when the id itself is what is missing).
fn policy_fail(label: &str, reason: &str) -> ConfigError {
    ConfigError::Policy {
        entry: label.to_owned(),
        reason: reason.to_owned(),
    }
}

/// Validates one `[[policy]]` entry's `kind` and its kind-specific
/// fields (each kind rejects the fields it does not use).
fn policy_kind_of(
    entry: &crate::model::PolicyCfg,
    label: &str,
) -> Result<halyard_core::policy::GateKind, ConfigError> {
    use crate::model::PolicyKindCfg;
    use halyard_core::policy::GateKind;
    let Some(kind) = entry.kind else {
        return Err(policy_fail(
            label,
            "`kind` is required (freeze | min-bump | max-bump | hold | cel)",
        ));
    };
    let packages: Vec<String> = entry.packages.iter().map(|p| p.trim().to_owned()).collect();
    if packages.iter().any(String::is_empty) {
        return Err(policy_fail(
            label,
            "`packages` entries must be non-empty globs",
        ));
    }
    let timed = entry.start.is_some() || entry.end.is_some();
    let bounded = entry.min.is_some() || entry.max.is_some();
    let expression = entry.expr.is_some();
    match kind {
        PolicyKindCfg::Freeze => {
            if !packages.is_empty()
                || bounded
                || expression
                || entry.file.is_some()
                || !entry.checks.is_empty()
            {
                return Err(policy_fail(
                    label,
                    "a freeze gate takes only `start`/`end` (no `packages`/`min`/`max`/`expr`/`file`)",
                ));
            }
            freeze_kind_of(entry, label)
        }
        PolicyKindCfg::Cel => {
            if !packages.is_empty()
                || timed
                || bounded
                || entry.file.is_some()
                || !entry.checks.is_empty()
            {
                return Err(policy_fail(
                    label,
                    "a cel gate takes only `expr` (no `packages`/`start`/`end`/`min`/`max`)",
                ));
            }
            let Some(expr) = entry
                .expr
                .as_deref()
                .map(str::trim)
                .filter(|e| !e.is_empty())
            else {
                return Err(policy_fail(label, "`expr` is required for a cel gate"));
            };
            halyard_core::cel::validate(expr).map_err(|reason| {
                policy_fail(label, &format!("`expr` does not parse: {reason}"))
            })?;
            Ok(GateKind::Cel {
                expr: expr.to_owned(),
            })
        }
        PolicyKindCfg::MinBump | PolicyKindCfg::MaxBump | PolicyKindCfg::Hold => {
            selector_kind_of(entry, label, kind, packages)
        }
        PolicyKindCfg::Codeowners => codeowners_kind_of(entry, label, packages),
        PolicyKindCfg::RequiredChecks => required_checks_kind_of(entry, label),
        PolicyKindCfg::Approvals => approvals_kind_of(entry, label, packages),
        PolicyKindCfg::VulnScan => vuln_scan_kind_of(entry, label, packages),
    }
}

/// The `vuln-scan` gate (M12 step 7, ADR-0074): `packages` selects the
/// releases to scan and nothing else.
fn vuln_scan_kind_of(
    entry: &crate::model::PolicyCfg,
    label: &str,
    packages: Vec<String>,
) -> Result<halyard_core::policy::GateKind, ConfigError> {
    if entry.start.is_some()
        || entry.end.is_some()
        || entry.min.is_some()
        || entry.max.is_some()
        || entry.expr.is_some()
        || entry.file.is_some()
        || !entry.checks.is_empty()
    {
        return Err(policy_fail(label, "a vuln-scan gate takes only `packages`"));
    }
    if packages.is_empty() {
        return Err(policy_fail(label, "`packages` must name at least one glob"));
    }
    Ok(halyard_core::policy::GateKind::VulnScan { packages })
}

/// The `approvals` gate (M12 step 6, ADR-0073): `packages` selects the
/// releases whose CODEOWNERs must have approved; nothing else.
fn approvals_kind_of(
    entry: &crate::model::PolicyCfg,
    label: &str,
    packages: Vec<String>,
) -> Result<halyard_core::policy::GateKind, ConfigError> {
    if entry.start.is_some()
        || entry.end.is_some()
        || entry.min.is_some()
        || entry.max.is_some()
        || entry.expr.is_some()
        || entry.file.is_some()
        || !entry.checks.is_empty()
    {
        return Err(policy_fail(
            label,
            "an approvals gate takes only `packages`",
        ));
    }
    if packages.is_empty() {
        return Err(policy_fail(label, "`packages` must name at least one glob"));
    }
    Ok(halyard_core::policy::GateKind::Approvals { packages })
}

/// The `required-checks` gate (M12 step 4, ADR-0071): a non-empty,
/// duplicate-free `checks` list and nothing else.
fn required_checks_kind_of(
    entry: &crate::model::PolicyCfg,
    label: &str,
) -> Result<halyard_core::policy::GateKind, ConfigError> {
    if !entry.packages.is_empty()
        || entry.start.is_some()
        || entry.end.is_some()
        || entry.min.is_some()
        || entry.max.is_some()
        || entry.expr.is_some()
        || entry.file.is_some()
    {
        return Err(policy_fail(
            label,
            "a required-checks gate takes only `checks`",
        ));
    }
    let checks: Vec<String> = entry
        .checks
        .iter()
        .map(|check| check.trim().to_owned())
        .collect();
    if checks.is_empty() {
        return Err(policy_fail(
            label,
            "`checks` must name at least one required check",
        ));
    }
    if checks.iter().any(String::is_empty) {
        return Err(policy_fail(
            label,
            "`checks` entries must be non-empty names",
        ));
    }
    let unique: std::collections::BTreeSet<&String> = checks.iter().collect();
    if unique.len() != checks.len() {
        return Err(policy_fail(label, "duplicate `checks` entry"));
    }
    Ok(halyard_core::policy::GateKind::RequiredChecks { checks })
}

/// The `codeowners` gate (M12 step 3, ADR-0070): `packages` selects the
/// releases to check, `file` optionally names the CODEOWNERS document.
fn codeowners_kind_of(
    entry: &crate::model::PolicyCfg,
    label: &str,
    packages: Vec<String>,
) -> Result<halyard_core::policy::GateKind, ConfigError> {
    if entry.start.is_some()
        || entry.end.is_some()
        || entry.min.is_some()
        || entry.max.is_some()
        || entry.expr.is_some()
        || !entry.checks.is_empty()
    {
        return Err(policy_fail(
            label,
            "a codeowners gate takes only `packages` and `file`",
        ));
    }
    if packages.is_empty() {
        return Err(policy_fail(label, "`packages` must name at least one glob"));
    }
    let file = match entry.file.as_deref().map(str::trim) {
        None => None,
        Some("") => return Err(policy_fail(label, "`file` must not be empty")),
        Some(path) => {
            if path.starts_with('/') || path.split('/').any(|part| part == "..") {
                return Err(policy_fail(
                    label,
                    "`file` must be a normalized repo-relative path",
                ));
            }
            Some(path.to_owned())
        }
    };
    Ok(halyard_core::policy::GateKind::Codeowners { packages, file })
}

/// The selector gates (`min-bump`, `max-bump`, `hold`): each rejects
/// the fields it does not use and requires a non-empty `packages` list.
fn selector_kind_of(
    entry: &crate::model::PolicyCfg,
    label: &str,
    kind: crate::model::PolicyKindCfg,
    packages: Vec<String>,
) -> Result<halyard_core::policy::GateKind, ConfigError> {
    use crate::model::{BumpLevel, PolicyKindCfg};
    use halyard_core::plan::Bump;
    use halyard_core::policy::GateKind;
    let bump_of = |level: BumpLevel| match level {
        BumpLevel::None => Bump::None,
        BumpLevel::Patch => Bump::Patch,
        BumpLevel::Minor => Bump::Minor,
        BumpLevel::Major => Bump::Major,
    };
    let timed = entry.start.is_some() || entry.end.is_some();
    let expression = entry.expr.is_some() || entry.file.is_some() || !entry.checks.is_empty();
    if timed || expression {
        let what = match kind {
            PolicyKindCfg::MinBump => "a min-bump gate takes only `packages` and `min`",
            PolicyKindCfg::MaxBump => "a max-bump gate takes only `packages` and `max`",
            _ => "a hold gate takes only `packages`",
        };
        return Err(policy_fail(label, what));
    }
    let fail_extra = |extra: bool, what: &str| -> Result<(), ConfigError> {
        if extra {
            Err(policy_fail(label, what))
        } else {
            Ok(())
        }
    };
    match kind {
        PolicyKindCfg::MinBump => {
            fail_extra(
                entry.max.is_some(),
                "a min-bump gate takes only `packages` and `min`",
            )?;
            if packages.is_empty() {
                return Err(policy_fail(label, "`packages` must name at least one glob"));
            }
            let Some(min) = entry.min else {
                return Err(policy_fail(label, "`min` is required for min-bump"));
            };
            if min == BumpLevel::None {
                return Err(policy_fail(
                    label,
                    "`min = \"none\"` gates nothing — a min-bump floor names patch, minor or major",
                ));
            }
            Ok(GateKind::MinBump {
                packages,
                min: bump_of(min),
            })
        }
        PolicyKindCfg::MaxBump => {
            fail_extra(
                entry.min.is_some(),
                "a max-bump gate takes only `packages` and `max`",
            )?;
            if packages.is_empty() {
                return Err(policy_fail(label, "`packages` must name at least one glob"));
            }
            let Some(max) = entry.max else {
                return Err(policy_fail(label, "`max` is required for max-bump"));
            };
            if max == BumpLevel::Major {
                return Err(policy_fail(
                    label,
                    "`max = \"major\"` can never fail — a max-bump ceiling names none, patch or minor",
                ));
            }
            Ok(GateKind::MaxBump {
                packages,
                max: bump_of(max),
            })
        }
        _ => {
            fail_extra(
                entry.min.is_some() || entry.max.is_some(),
                "a hold gate takes only `packages`",
            )?;
            if packages.is_empty() {
                return Err(policy_fail(label, "`packages` must name at least one glob"));
            }
            Ok(GateKind::Hold { packages })
        }
    }
}

/// The `freeze` gate's window: both bounds strict RFC 3339 UTC and
/// `start < end`.
fn freeze_kind_of(
    entry: &crate::model::PolicyCfg,
    label: &str,
) -> Result<halyard_core::policy::GateKind, ConfigError> {
    let parse = |field: &str, value: Option<&str>| {
        value
            .and_then(halyard_core::policy::parse_rfc3339_utc)
            .ok_or_else(|| {
                policy_fail(
                    label,
                    &format!("`{field}` must be an RFC 3339 UTC timestamp (YYYY-MM-DDTHH:MM:SSZ)"),
                )
            })
    };
    let start = parse("start", entry.start.as_deref())?;
    let end = parse("end", entry.end.as_deref())?;
    if start >= end {
        return Err(policy_fail(label, "`start` must be before `end`"));
    }
    Ok(halyard_core::policy::GateKind::Freeze { start, end })
}
