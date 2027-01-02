//! HALYARD pure core: types, the `halyard-plan/v1` contract and the planner.
//!
//! This crate is the functional core of the pipeline (§4 of
//! `docs/HALYARD_ARCHITECTURE.md`): **no I/O, no clocks, no environment
//! access**. Everything here is a pure function of its inputs so planning is
//! reproducible and testable in isolation.
//!
//! Layer rules (§7.2): this crate may only depend on `semver`, `smallvec`,
//! `bstr`, `blake3` and `serde` (plus `serde_json` for the canonical-JSON
//! plan hash per ADR-0005, and the feature-gated schema-generation
//! dependencies documented in `docs/adr/0001-schema-gen-deps-in-core.md`).
//!
//! Module map (M1.1 foundation, M1.5–M1.7 discovery, M1.9 planner):
//!
//! * [`id`] — `PkgId`, `Sym` and the interner (§5.1).
//! * [`bitset`] — `SmallBitset` (§5.7).
//! * [`package`] — `Workspace`, `Package`, `DepEdge`, groups, tag
//!   templates (§5.3/§6.6/A.3).
//! * [`reason`] — `Oid`, `Reason`, `ReasonChain`, `VersionResolution`
//!   (§5.5/§5.6).
//! * [`history`] — `RelevantCommit`, `HistoryDigest`, the
//!   `HistoryProvider` seam and `ReleaseRefs` (§5.7, §8.2).
//! * [`canonical`] — canonical JSON + `plan_hash` (§5.8, I3).
//! * the `plan` module — the `halyard-plan/v1` wire format (§5.8).
//! * [`bump`] — bump application + commit mapping, canonical (ADR-0008).
//! * [`rewrite`] — the appendix-A.2 requirement rewriter (ADR-0008).
//! * [`planner`] — the pure `plan()` (M1.9, §4, A.1; ADR-0007).
//! * [`release_state`] — the §11.1 step-2 stateless manifest-vs-tags
//!   reconciliation behind the forge machine's tag phase.
//! * [`glob`] — member-pattern matcher shared by the adapters (§6.2).
//! * [`discover`] — the `EcosystemAdapter` seam, `DiscoverCtx`,
//!   `RawPackage` and `E-DISC-*` errors (§6, §7.3).
//! * [`edit`] — the adapter edit seam outcomes/failures (§7.3 edit
//!   subset, M3.1/M3.3).
//! * [`lockfile`] — the adapter lockfile seam outcomes/changes/failures
//!   (§7.3 lockfile subset, §9.2, M3.2).
//! * [`graph`] — CSR adjacency, topological order, SCCs, `E-GRAPH-CYCLE`
//!   with the dev-cycle exemption (§6.6, M1.7).
//! * [`affected`] — the affected-package selector: the pure
//!   transitive-dependent closure over the reverse edges (§16.3, M10).
//! * [`policy`] — release gates as code: the `[[policy]]` gate
//!   evaluation over the pending plan (M12 step 1, ADR-0068).
//! * [`cel`] — the CEL-subset expression evaluator behind the `cel`
//!   gate (M12 step 2, ADR-0069).
//! * [`codeowners`] — the CODEOWNERS grammar subset behind the
//!   `codeowners` gate (M12 step 3, ADR-0070).
//! * [`checks`] — the checks-report document behind the
//!   `required-checks` gate (M12 step 4, ADR-0071).
//! * [`approvals`] — the PR-review document behind the `approvals`
//!   gate (M12 step 6, ADR-0073).
//! * [`advisories`] — the advisory-database document behind the
//!   `vuln-scan` gate (M12 step 7, ADR-0074).
//! * [`tool_graph`] — the Turborepo/Nx/Bazel graph helpers: parse the
//!   tools' emitted graphs and reconcile them against the workspace
//!   graph (M10 step 3, ADR-0066).
//! * [`ci_selector`] — the CI-selector adapters: the selection rendered
//!   in Turborepo/Nx/Bazel's own grammars (§16.3/M10 step 2, ADR-0034).
//! * [`link`] — polyglot link rules (§6.5, M1.7).
#![forbid(unsafe_code)]

pub mod advisories;
pub mod affected;
pub mod approvals;
pub mod bitset;
pub mod bump;
pub mod canonical;
pub mod cel;
pub mod change_file;
pub mod checks;
pub mod ci_selector;
pub mod codeowners;
pub mod discover;
pub mod edit;
pub mod glob;
pub mod graph;
pub mod history;
pub mod id;
pub mod link;
pub mod lockfile;
pub mod package;
pub mod plan;
pub mod planner;
pub mod policy;
pub mod reason;
pub mod release_state;
pub mod rewrite;
pub mod tool_graph;
pub mod trie;

pub use affected::{
    AffectedReason, AffectedRow, AffectedSelection, affected_selection, changed_from_digest,
};
pub use bitset::SmallBitset;
pub use bstr::BString;
pub use canonical::{blake3_hex, canonical_json, plan_hash};
pub use change_file::{ChangeBump, ChangeFiles, ChangeNote};
pub use discover::{
    DiscoverCtx, DiscoverError, DiscoveryWarning, EcosystemAdapter, Facets, ManifestFormat, RawDep,
    RawPackage, RawVersionSource,
};
pub use edit::{EditFailure, EditOutcome};
pub use graph::{GraphError, WorkspaceGraph};
pub use history::{
    AuthorRef, BaseRef, CommitIdx, FixedHistory, HistoryDigest, HistoryProvider, ParsedCommit,
    ReleaseRefs, RelevantCommit, Trailer,
};
pub use id::{Interner, PkgId, Sym};
pub use link::{ExplicitLinkSpec, LinkEdge, LinkMode, LinkRule, detect_links};
pub use lockfile::{LockfileFailure, LockfileOutcome, LockfileVersionChange, NativeRefreshError};
pub use package::{
    DepEdge, DepKind, Ecosystem, Group, GroupId, GroupPolicy, ManifestSite, Package, PathFilter,
    RelPath, ReqSpec, Span, TagTemplate, TagTemplateError, VersionSource, Workspace,
    WorkspaceProtocol,
};
pub use plan::{
    Bump, PLAN_SCHEMA_V1, Plan, PlanChangelog, PlanEdit, PlanPatch, PlanPublish, PlanReason,
    PlanRelease, PlanSkip,
};
pub use planner::{CascadeMode, GroupMode, MaintenanceLine, PlanConfig, PlanError, Snapshot, plan};
pub use reason::{CascadeWhy, Oid, Reason, ReasonChain, VersionResolution};
pub use release_state::{
    PackageTagState, PendingRelease, PlannedRelease, TagState, pending_releases, reconcile_tags,
};
pub use rewrite::{
    RewriteOutcome, UnchangedReason, UnrewritableReason, UpperBoundPolicy, VersionError,
    rewrite_requirement,
};
pub use trie::{Trie, TrieNode, build_trie, layout_hash};
