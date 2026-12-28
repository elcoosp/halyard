//! The Blood adapter's edit half — the **tag-only** fail-closed posture
//! (M8 ADR-0064).
//!
//! Blood releases are versioned by the repository release tag
//! (`v{version}`); the manifest `version:` row is optional and not
//! maintained in the real libraries (ADR-0064 D1), so the planner
//! emits no own-version edit for a Blood package. The edit seam
//! therefore has no legitimate input; any patch that reaches it is a
//! plan-contract violation and fails closed (`E-EDIT-PATCHES`) without
//! touching the bytes — invariant I4 trivially: *all* bytes survive.

use halyard_core::edit::{EditFailure, EditOutcome};
use halyard_core::package::RelPath;
use halyard_core::plan::PlanPatch;

/// The tag-only edit seam: Blood manifests carry no editable version
/// row, so every patch fails closed and the content is never mutated.
pub fn edit_versions(
    file: &RelPath,
    content: &[u8],
    patches: &[PlanPatch],
) -> Result<EditOutcome, EditFailure> {
    // The sibling adapters' posture for a legitimate empty pass (nothing
    // to apply, nothing changed) — a Blood plan never carries manifest
    // edits, so this is the only `Ok` shape the seam returns.
    if patches.is_empty() {
        return Ok(EditOutcome {
            content: content.to_vec(),
            applied: 0,
            skipped: 0,
        });
    }
    let Some(first) = patches.first() else {
        return Ok(EditOutcome {
            content: content.to_vec(),
            applied: 0,
            skipped: 0,
        });
    };
    Err(EditFailure::SpanMismatch {
        file: file.to_string(),
        start: first.start,
        end: first.end,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn patches_fail_closed_untouched() {
        let file = RelPath::new("package.blood").expect("fixture path");
        let patches = [PlanPatch {
            start: 0,
            end: 4,
            text: "name".to_owned(),
        }];
        let err = edit_versions(&file, b"Package { name: \"a\" }\n", &patches)
            .expect_err("tag-only manifests carry no editable row");
        assert_eq!(err.code(), "E-EDIT-PATCHES");
    }

    #[test]
    fn empty_passes_return_the_verbatim_bytes() {
        let file = RelPath::new("package.blood").expect("fixture path");
        let out = edit_versions(&file, b"Package { name: \"a\" }\n", &[])
            .expect("an empty pass applies nothing");
        assert_eq!(out.content, b"Package { name: \"a\" }\n");
        assert_eq!((out.applied, out.skipped), (0, 0));
    }
}
