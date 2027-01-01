# E-DISC-SPARSE

**Code:** `E-DISC-SPARSE` · **Area:** discovery (M10 scale) · **Raised by:**
the pipeline's sparse-checkout guard

## What it means

The repository is a `git sparse-checkout` whose cone excludes one or
more committed package manifests. Discovery walks the working tree, so
planning over that slice would silently shrink the workspace: the hidden
packages would neither release nor cascade, with no other error.

## Cause

- `git sparse-checkout set <dir>` narrowed the cone below the package
  directories (`crates/*`, workspace members, `Directory.Packages.props`
  scopes, …), or
- a sparse cone that no longer covers the workspace after packages were
  added outside it.

Manually set `skip-worktree` index bits without sparse-checkout
configuration are not probed (they are an explicit index state, not a
sparse checkout): the guard reads the sparse-checkout configuration.

A sparse checkout whose cone covers **every** committed manifest is
complete and is not refused — the guard only fires when a committed
manifest-shaped path is absent from the working tree.

## Fix

Widen the sparse cone to include the workspace, or disable sparse
checkout and check the full tree out. The error names the hidden
manifests and the first directory to add.

## Command

```bash
git sparse-checkout add <dir>        # widen the cone to the hidden packages
git sparse-checkout disable          # or restore the full working tree
git ls-files | grep -E 'Cargo\.toml|package\.json|pyproject\.toml'
halyard doctor                       # reports sparse-checkout posture
```
