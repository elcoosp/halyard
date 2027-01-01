//! Sparse-checkout awareness (M10 scale): a sparse slice of the working
//! tree must never read as "these packages do not exist".
//!
//! Discovery walks the **working tree** (§6.1). Under
//! `git sparse-checkout` the committed tree still carries every package
//! manifest, but the working tree carries only the sparse cone — a
//! glob-member workspace (`members = ["crates/*"]`) would silently
//! shrink, and a plan computed over the slice would release the wrong
//! set with no error at all. This module answers the honest question:
//! *which committed manifest-shaped paths are not checked out?*
//!
//! Behaviour is decided by the caller from the [`SparseStatus`]: when
//! the checkout is sparse and hides no committed manifest (the cone
//! covers the workspace), the workspace is complete and planning
//! proceeds; when a committed manifest is hidden, the caller refuses
//! (`E-DISC-SPARSE`) naming the paths and the `git sparse-checkout add`
//! fix rather than shrinking the workspace.
//!
//! In-process only (gix; invariant I6 — no `git` subprocess).

use std::path::Path;

use bstr::ByteSlice as _;
use gix::hash::ObjectId;
use gix::objs::Find as _;

use crate::{GitError, map_git_err};

/// The sparse-checkout posture of one repository.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SparseStatus {
    /// True when sparse-checkout is configured (`core.sparseCheckout`
    /// set, or a non-empty `$GIT_DIR/info/sparse-checkout` file).
    pub active: bool,
    /// Committed HEAD-tree paths matching the caller's predicate that
    /// are absent from the working tree, sorted (empty when sparse mode
    /// is off — the working tree is then the committed tree by
    /// construction).
    pub hidden: Vec<String>,
}

/// Measures the sparse-checkout posture under `root`: active flag plus
/// the committed paths matching `is_package_manifest` that are missing
/// from the working tree.
///
/// # Errors
///
/// [`GitError::Open`] when `root` is not a git repository,
/// [`GitError::Head`]/[`GitError::Object`] when HEAD's tree cannot be
/// read.
pub fn sparse_status(
    root: &Path,
    is_package_manifest: &dyn Fn(&str) -> bool,
) -> Result<SparseStatus, GitError> {
    // Cheap gate first: without a non-empty sparse-checkout patterns
    // file git excludes nothing, so the working tree is the committed
    // tree and no object is opened (the planning path stays cheap on
    // every non-sparse repository).
    let Some(git_dir) = git_dir_path(root) else {
        return Ok(SparseStatus::default());
    };
    let has_patterns =
        std::fs::metadata(git_dir.join("info/sparse-checkout")).is_ok_and(|meta| meta.len() > 0);
    if !has_patterns {
        return Ok(SparseStatus::default());
    }
    let repo = gix::open(root).map_err(|e| GitError::Open {
        path: root.display().to_string(),
        message: e.to_string(),
    })?;
    let configured = repo
        .config_snapshot()
        .boolean("core.sparseCheckout")
        .unwrap_or(false);
    if !configured {
        return Ok(SparseStatus::default());
    }
    let head = repo.head_id().ok().map(gix::Id::detach);
    let Some(head) = head else {
        // Sparse mode is configured but nothing is committed: no
        // committed manifest can be hidden.
        return Ok(SparseStatus {
            active: true,
            hidden: Vec::new(),
        });
    };
    let tree_id = repo
        .find_commit(head)
        .map_err(|e| map_git_err("E-GIT-OBJECT", format!("cannot read commit {head}: {e}")))?
        .tree_id()
        .map_err(|e| map_git_err("E-GIT-OBJECT", format!("cannot read tree of {head}: {e}")))?
        .detach();
    let mut hidden = Vec::new();
    collect_hidden(&repo, root, tree_id, "", is_package_manifest, &mut hidden)?;
    hidden.sort();
    hidden.dedup();
    Ok(SparseStatus {
        active: true,
        hidden,
    })
}

/// Walks one tree, collecting committed manifest-shaped file paths that
/// are absent from the working tree.
fn collect_hidden(
    repo: &gix::Repository,
    root: &Path,
    tree_id: ObjectId,
    prefix: &str,
    is_package_manifest: &dyn Fn(&str) -> bool,
    hidden: &mut Vec<String>,
) -> Result<(), GitError> {
    let mut buffer = Vec::new();
    let data = repo
        .try_find(&tree_id, &mut buffer)
        .map_err(|e| map_git_err("E-GIT-OBJECT", format!("cannot read tree {tree_id}: {e}")))?
        .ok_or_else(|| GitError::Object {
            message: format!("tree {tree_id} is missing from the object database"),
        })?;
    if data.kind != gix::objs::Kind::Tree {
        return Err(GitError::Object {
            message: format!("object {tree_id} is a {}, not a tree", data.kind),
        });
    }
    for entry in gix::objs::TreeRefIter::from_bytes(data.data, repo.object_hash()) {
        let entry = entry.map_err(|e| {
            map_git_err(
                "E-GIT-OBJECT",
                format!("tree {tree_id} has an unreadable entry: {e}"),
            )
        })?;
        let name = entry.filename.to_str_lossy();
        let path = if prefix.is_empty() {
            name.into_owned()
        } else {
            format!("{prefix}/{name}")
        };
        if entry.mode.is_tree() {
            collect_hidden(
                repo,
                root,
                entry.oid.to_owned(),
                &path,
                is_package_manifest,
                hidden,
            )?;
        } else if is_package_manifest(&path) && !root.join(&path).is_file() {
            hidden.push(path);
        }
    }
    Ok(())
}

/// The repository's git directory without opening the object
/// database: `.git` itself when it is a directory, the `gitdir:` target
/// when it is a gitfile (linked worktrees), `None` outside a repository.
fn git_dir_path(root: &Path) -> Option<std::path::PathBuf> {
    let dot = root.join(".git");
    let meta = std::fs::metadata(&dot).ok()?;
    if meta.is_dir() {
        return Some(dot);
    }
    let text = std::fs::read_to_string(&dot).ok()?;
    let target = text.trim().strip_prefix("gitdir:")?.trim();
    let path = std::path::PathBuf::from(target);
    Some(if path.is_absolute() {
        path
    } else {
        root.join(path)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use halyard_test_support::fixture::{CommitSpec, GitFixture};

    /// The Cargo manifest predicate the discovery walk shares.
    fn is_cargo_manifest(path: &str) -> bool {
        path == "Cargo.toml" || path.ends_with("/Cargo.toml")
    }

    fn three_crate_fixture(label: &str) -> Result<GitFixture, Box<dyn std::error::Error>> {
        let mut fx = GitFixture::new(label)?;
        fx.commit_with(&CommitSpec::files(
            vec![
                (
                    "Cargo.toml".to_owned(),
                    "[workspace]\nmembers = [\"crates/*\"]\n".to_owned(),
                ),
                (
                    "crates/a/Cargo.toml".to_owned(),
                    "[package]\nname = \"a\"\nversion = \"0.1.0\"\n".to_owned(),
                ),
                (
                    "crates/b/Cargo.toml".to_owned(),
                    "[package]\nname = \"b\"\nversion = \"0.1.0\"\n".to_owned(),
                ),
                (
                    "crates/c/Cargo.toml".to_owned(),
                    "[package]\nname = \"c\"\nversion = \"0.1.0\"\n".to_owned(),
                ),
            ],
            "feat: scaffold",
        ))?;
        Ok(fx)
    }

    #[test]
    fn a_full_checkout_is_not_sparse_and_hides_nothing() -> Result<(), Box<dyn std::error::Error>> {
        let fx = three_crate_fixture("sparse-full")?;
        let status = sparse_status(fx.root(), &is_cargo_manifest)?;
        assert!(!status.active, "no sparse config: not a sparse checkout");
        assert_eq!(status.hidden, Vec::<String>::new());
        Ok(())
    }

    #[test]
    fn a_sparse_cone_reports_the_committed_manifests_it_hides()
    -> Result<(), Box<dyn std::error::Error>> {
        let fx = three_crate_fixture("sparse-hidden")?;
        fx.run_git(&["sparse-checkout", "set", "crates/a"])?;
        assert!(!fx.root().join("crates/b/Cargo.toml").exists());
        let status = sparse_status(fx.root(), &is_cargo_manifest)?;
        assert!(
            status.active,
            "git sparse-checkout set activates sparse mode"
        );
        assert_eq!(
            status.hidden,
            vec![
                "crates/b/Cargo.toml".to_owned(),
                "crates/c/Cargo.toml".to_owned()
            ],
            "the hidden committed manifests are named, not silently dropped"
        );
        Ok(())
    }

    #[test]
    fn a_sparse_cone_covering_every_manifest_is_complete() -> Result<(), Box<dyn std::error::Error>>
    {
        let fx = three_crate_fixture("sparse-complete")?;
        fx.run_git(&["sparse-checkout", "set", "crates"])?;
        let status = sparse_status(fx.root(), &is_cargo_manifest)?;
        assert!(status.active);
        assert_eq!(
            status.hidden,
            Vec::<String>::new(),
            "every committed manifest is in the cone: the workspace is complete"
        );
        Ok(())
    }

    #[test]
    fn a_manifest_deleted_outside_sparse_mode_is_not_a_sparse_hiding()
    -> Result<(), Box<dyn std::error::Error>> {
        let fx = three_crate_fixture("sparse-nonsparse")?;
        std::fs::remove_dir_all(fx.root().join("crates/b"))?;
        let status = sparse_status(fx.root(), &is_cargo_manifest)?;
        assert!(!status.active);
        assert_eq!(
            status.hidden,
            Vec::<String>::new(),
            "a deleted working-tree file outside sparse mode is not a sparse cone"
        );
        Ok(())
    }
}
