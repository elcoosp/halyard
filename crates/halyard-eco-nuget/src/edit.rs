//! The nuget adapter's edit half — the semantic in-place version patch
//! (M2 of ADR-0059, the release half; CPM slice 3 for the central
//! props file).
//!
//! The plan's own-version byte patches re-apply **semantically and in
//! place** (invariant I4): each patch span must land on the element
//! pack consumes — the `<PackageVersion>` property's value text when
//! present, else the `<Version>` property's (the documented
//! *"Default is the value of `$(Version)`"* resolution) — the value's
//! inner bytes swap for the plan's target, and the surrounding markup —
//! comments, attribute order, indentation, whitespace — never moves. A
//! re-parse read-back verifies the project now carries the target
//! before the patch is accepted (the §9.1 semantic check); any other
//! outcome fails closed (`E-EDIT-PATCHES` / `E-EDIT-VERIFY`) with the
//! input bytes untouched.
//!
//! A `Directory.Packages.props` routes here too (CPM slice 3): its
//! editable slots are the `<PackageVersion>` rows' version texts —
//! exactly the spans discovery puts on a version-less
//! `<PackageReference>` row's site — so a central bump lands in the
//! props file and the project files keep their bytes. A
//! `<PackageReference Version="...">` attribute is the other dependency
//! pin the planner rewrites when the member bumps (CPM slice 4), so it
//! is an editable slot too.
//!
//! A project carrying only the `VersionPrefix`/`VersionSuffix`
//! composite has no slot at all (the composite is evaluation semantics
//! — discovery plans no site), so a patch aimed at it refuses. A patch
//! whose text already equals the current value is the idempotent
//! re-run (I1): matched, counted as skipped, bytes verbatim.

use halyard_core::edit::{EditFailure, EditOutcome};
use halyard_core::package::RelPath;
use halyard_core::plan::PlanPatch;

use crate::central;
use crate::grammar;

/// The semantic patch: validate every patch span against the file's
/// editable slots (the project's pack slot, or the central row's
/// version text for a `Directory.Packages.props`), swap the inner bytes
/// right-to-left, and verify by re-parse before returning.
pub fn edit_versions(
    file: &RelPath,
    content: &[u8],
    patches: &[PlanPatch],
) -> Result<EditOutcome, EditFailure> {
    // The sibling adapters' posture for a legitimate empty pass (nothing
    // to apply, nothing changed).
    if patches.is_empty() {
        return Ok(EditOutcome {
            content: content.to_vec(),
            applied: 0,
            skipped: 0,
        });
    }
    let file_string = file.to_string();
    if is_central_props(&file_string) {
        return edit_central(&file_string, content, patches);
    }
    let text = std::str::from_utf8(content).map_err(|_| EditFailure::Parse {
        file: file_string.clone(),
        message: "the project file is not valid UTF-8".to_owned(),
    })?;
    let csproj = grammar::parse_csproj(text, &file_string).map_err(|error| EditFailure::Parse {
        file: file_string.clone(),
        message: error.to_string(),
    })?;
    // The editable slots: the element pack consumes — `PackageVersion`
    // when present, else `Version` (the documented resolution) — and
    // every `<PackageReference Version="...">` attribute, the dependency
    // pin the planner rewrites when the member bumps.
    let mut targets = Vec::with_capacity(patches.len());
    for patch in patches {
        let Some(slot) = slot_of(&csproj, patch) else {
            return Err(EditFailure::SpanMismatch {
                file: file_string.clone(),
                start: patch.start,
                end: patch.end,
            });
        };
        targets.push((slot, patch));
    }
    let (out, applied, skipped) = splice(&file_string, content, patches)?;
    // The read-back verify (§9.1): the re-parsed project carries the
    // target the patch aimed at — never a guessed half-application.
    let bumped = std::str::from_utf8(&out).map_err(|_| EditFailure::Parse {
        file: file_string.clone(),
        message: "the patched project file is not valid UTF-8".to_owned(),
    })?;
    let reparsed =
        grammar::parse_csproj(bumped, &file_string).map_err(|error| EditFailure::Parse {
            file: file_string.clone(),
            message: format!("read-back re-parse failed: {error}"),
        })?;
    for (slot, patch) in targets {
        let carries = match slot {
            Slot::Pack => reparsed
                .package_version
                .as_ref()
                .or(reparsed.version.as_ref())
                .is_some_and(|field| field.text == patch.text),
            Slot::Reference(index) => reparsed
                .package_refs
                .get(index)
                .and_then(|row| row.version.as_ref())
                .is_some_and(|field| field.text == patch.text),
            Slot::ReferenceOverride(index) => reparsed
                .package_refs
                .get(index)
                .and_then(|row| row.version_override.as_ref())
                .is_some_and(|field| field.text == patch.text),
        };
        if !carries {
            return Err(EditFailure::Parse {
                file: file_string.clone(),
                message: format!(
                    "read-back verify: the project does not carry {:?} at the patched slot \
                     after the patch — nothing was mutated",
                    patch.text
                ),
            });
        }
    }
    Ok(EditOutcome {
        content: out,
        applied,
        skipped,
    })
}

/// One editable slot of a project file.
enum Slot {
    /// The pack version (`PackageVersion`, else `Version`).
    Pack,
    /// The `Version` attribute of the `PackageReference` row at this
    /// index.
    Reference(usize),
    /// The `VersionOverride` attribute of the `PackageReference` row at
    /// this index (the CPM per-project override).
    ReferenceOverride(usize),
}

/// Maps one patch span onto its editable slot.
fn slot_of(csproj: &grammar::Csproj, patch: &PlanPatch) -> Option<Slot> {
    let pack = csproj
        .package_version
        .as_ref()
        .or(csproj.version.as_ref())
        .map(|field| field.span);
    if pack.is_some_and(|span| span.start == patch.start && span.end == patch.end) {
        return Some(Slot::Pack);
    }
    let at = |field: &grammar::ValueField| {
        field.span.start == patch.start && field.span.end == patch.end
    };
    if let Some(index) = csproj
        .package_refs
        .iter()
        .position(|row| row.version_override.as_ref().is_some_and(at))
    {
        return Some(Slot::ReferenceOverride(index));
    }
    csproj
        .package_refs
        .iter()
        .position(|row| row.version.as_ref().is_some_and(at))
        .map(Slot::Reference)
}

/// The central props edit (CPM slice 3): each patch span must land on a
/// `<PackageVersion>` row's version text; the swap is the same
/// right-to-left splice, and a re-parse confirms the rows survived.
fn edit_central(
    file: &str,
    content: &[u8],
    patches: &[PlanPatch],
) -> Result<EditOutcome, EditFailure> {
    let text = std::str::from_utf8(content).map_err(|_| EditFailure::Parse {
        file: file.to_owned(),
        message: "the central props file is not valid UTF-8".to_owned(),
    })?;
    let props = central::parse_central_props(text);
    let mut targets = Vec::with_capacity(patches.len());
    for patch in patches {
        let Some(slot) = central_slot(&props, patch) else {
            return Err(EditFailure::SpanMismatch {
                file: file.to_owned(),
                start: patch.start,
                end: patch.end,
            });
        };
        targets.push((slot, patch));
    }
    let (out, applied, skipped) = splice(file, content, patches)?;
    let bumped = std::str::from_utf8(&out).map_err(|_| EditFailure::Parse {
        file: file.to_owned(),
        message: "the patched central props file is not valid UTF-8".to_owned(),
    })?;
    let reparsed = central::parse_central_props(bumped);
    if reparsed.versions.len() != props.versions.len()
        || reparsed.globals.len() != props.globals.len()
    {
        return Err(EditFailure::Parse {
            file: file.to_owned(),
            message: format!(
                "read-back verify: the props file carries {} central rows and {} global rows \
                 after the patch, expected {} and {} — nothing was mutated",
                reparsed.versions.len(),
                reparsed.globals.len(),
                props.versions.len(),
                props.globals.len()
            ),
        });
    }
    for (slot, patch) in targets {
        let carries = match slot {
            CentralSlot::Version(index) => reparsed
                .versions
                .get(index)
                .is_some_and(|row| row.version == patch.text),
            CentralSlot::Global(index) => reparsed
                .globals
                .get(index)
                .is_some_and(|row| row.version == patch.text),
        };
        if !carries {
            return Err(EditFailure::Parse {
                file: file.to_owned(),
                message: format!(
                    "read-back verify: the patched central row does not carry {:?} after the \
                     patch — nothing was mutated",
                    patch.text
                ),
            });
        }
    }
    Ok(EditOutcome {
        content: out,
        applied,
        skipped,
    })
}

/// One editable slot of a `Directory.Packages.props`.
enum CentralSlot {
    /// A `<PackageVersion>` row at this index.
    Version(usize),
    /// A `<GlobalPackageReference>` row at this index.
    Global(usize),
}

/// Maps one patch span onto its central row slot.
fn central_slot(props: &central::CentralProps, patch: &PlanPatch) -> Option<CentralSlot> {
    let matches = |row: &central::CentralVersion| {
        row.version_span.start == patch.start && row.version_span.end == patch.end
    };
    if let Some(index) = props.versions.iter().position(matches) {
        return Some(CentralSlot::Version(index));
    }
    props
        .globals
        .iter()
        .position(matches)
        .map(CentralSlot::Global)
}

/// True for a `Directory.Packages.props` at any depth (the CPM scope
/// files discovery reads).
fn is_central_props(file: &str) -> bool {
    file.rsplit('/').next() == Some("Directory.Packages.props")
}

/// Swaps the validated patch bytes right-to-left (the idempotent re-run
/// skips a value that already carries the target).
fn splice(
    file: &str,
    content: &[u8],
    patches: &[PlanPatch],
) -> Result<(Vec<u8>, usize, usize), EditFailure> {
    // Validate the spans are in bounds before any byte moves (the
    // manifest drifted check — a patch beyond the file cannot match a
    // slot, but stay defensive about the splice bounds).
    let mut out = content.to_vec();
    let mut applied = 0usize;
    let mut skipped = 0usize;
    let mut ordered: Vec<&PlanPatch> = patches.iter().collect();
    ordered.sort_by_key(|patch| patch.start);
    for patch in ordered.into_iter().rev() {
        let start = patch.start as usize;
        let end = patch.end as usize;
        if end > out.len() || start > end {
            return Err(EditFailure::SpanMismatch {
                file: file.to_owned(),
                start: patch.start,
                end: patch.end,
            });
        }
        let carried = out
            .get(start..end)
            .is_some_and(|current| current == patch.text.as_bytes());
        if carried {
            // The idempotent re-run (I1): the value already carries the
            // target — matched, nothing to rewrite.
            skipped += 1;
            continue;
        }
        out.splice(start..end, patch.text.as_bytes().iter().copied());
        applied += 1;
    }
    Ok((out, applied, skipped))
}

#[cfg(test)]
mod tests {
    use super::*;

    const APP: &str = "<Project Sdk=\"Microsoft.NET.Sdk\"><PropertyGroup><PackageId>App</PackageId>\
         <PackageVersion>1.2.3</PackageVersion></PropertyGroup></Project>";

    const PROPS: &str = r#"<Project>
  <ItemGroup>
    <PackageVersion Include="Serilog" Version="3.1.1" />
  </ItemGroup>
</Project>
"#;

    #[test]
    fn swaps_the_value_and_preserves_the_markup() {
        let file = RelPath::new("src/app/App.csproj").expect("fixture path");
        // The PackageVersion value's span: the "1.2.3" between the tags.
        let start =
            u32::try_from(APP.find("<PackageVersion>").expect("fixture")).expect("fits") + 16;
        let patches = [PlanPatch {
            start,
            end: start + 5,
            text: "1.3.0".to_owned(),
        }];
        let out = edit_versions(&file, APP.as_bytes(), &patches).expect("applies");
        assert_eq!((out.applied, out.skipped), (1, 0));
        assert_eq!(
            String::from_utf8(out.content).expect("utf-8"),
            APP.replace("<PackageVersion>1.2.3", "<PackageVersion>1.3.0")
        );
    }

    #[test]
    fn a_span_off_the_slot_refuses() {
        let file = RelPath::new("src/app/App.csproj").expect("fixture path");
        let start = u32::try_from(APP.find("App</PackageId>").expect("fixture")).expect("fits");
        let patches = [PlanPatch {
            start,
            end: start + 1,
            text: "1.3.0".to_owned(),
        }];
        let err = edit_versions(&file, APP.as_bytes(), &patches).expect_err("refuses");
        assert_eq!(err.code(), "E-EDIT-PATCHES");
    }

    #[test]
    fn the_idempotent_rerun_skips_the_matched_value() {
        let file = RelPath::new("src/app/App.csproj").expect("fixture path");
        let start =
            u32::try_from(APP.find("<PackageVersion>").expect("fixture")).expect("fits") + 16;
        let patches = [PlanPatch {
            start,
            end: start + 5,
            text: "1.2.3".to_owned(),
        }];
        let out = edit_versions(&file, APP.as_bytes(), &patches).expect("applies");
        assert_eq!((out.applied, out.skipped), (0, 1), "already carried");
        assert_eq!(out.content, APP.as_bytes(), "the bytes are verbatim");
    }

    #[test]
    fn empty_passes_return_the_verbatim_bytes() {
        let file = RelPath::new("src/app/App.csproj").expect("fixture path");
        let out = edit_versions(&file, APP.as_bytes(), &[]).expect("an empty pass");
        assert_eq!(out.content, APP.as_bytes());
        assert_eq!((out.applied, out.skipped), (0, 0));
    }

    #[test]
    fn a_central_row_version_swaps_in_place() {
        let file = RelPath::new("Directory.Packages.props").expect("fixture path");
        let start = u32::try_from(PROPS.find("3.1.1").expect("fixture")).expect("fits");
        let patches = [PlanPatch {
            start,
            end: start + 5,
            text: "3.2.0".to_owned(),
        }];
        let out = edit_versions(&file, PROPS.as_bytes(), &patches).expect("applies");
        assert_eq!((out.applied, out.skipped), (1, 0));
        assert_eq!(
            String::from_utf8(out.content).expect("utf-8"),
            PROPS.replace("3.1.1", "3.2.0")
        );
    }

    #[test]
    fn a_central_off_row_patch_refuses() {
        let file = RelPath::new("Directory.Packages.props").expect("fixture path");
        let start = u32::try_from(PROPS.find("Serilog").expect("fixture")).expect("fits");
        let patches = [PlanPatch {
            start,
            end: start + 7,
            text: "3.2.0".to_owned(),
        }];
        let err = edit_versions(&file, PROPS.as_bytes(), &patches).expect_err("refuses");
        assert_eq!(err.code(), "E-EDIT-PATCHES");
    }
}
