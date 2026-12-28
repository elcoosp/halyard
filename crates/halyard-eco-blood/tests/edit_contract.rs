//! The Blood ecosystem's edit contract (M8, ADR-0064): tag-only
//! manifests carry no editable version row, so the edit seam fails
//! closed on any patch and returns an empty pass verbatim.

use halyard_core::EcosystemAdapter;
use halyard_core::package::RelPath;
use halyard_core::plan::PlanPatch;
use halyard_eco_blood::BloodAdapter;

#[test]
fn any_patch_fails_closed_and_the_bytes_survive() {
    let file = RelPath::new("pkg/clot/package.blood").expect("fixture path");
    let content = b"Package {\n    name: \"clot\"\n    version: \"0.15.0\"\n}\n";
    let patch = PlanPatch {
        start: 38,
        end: 44,
        text: "0.16.0".to_owned(),
    };
    let err = BloodAdapter::new()
        .edit_versions(&file, content, &[patch])
        .expect_err("tag-only: no editable manifest row");
    assert_eq!(err.code(), "E-EDIT-PATCHES");
}

#[test]
fn an_empty_pass_is_the_verbatim_bytes() {
    let file = RelPath::new("package.blood").expect("fixture path");
    let content = b"Package {\n    name: \"trabecule\"\n}\n";
    let out = BloodAdapter::new()
        .edit_versions(&file, content, &[])
        .expect("an empty pass applies nothing");
    assert_eq!(out.content, content);
    assert_eq!((out.applied, out.skipped), (0, 0));
}
