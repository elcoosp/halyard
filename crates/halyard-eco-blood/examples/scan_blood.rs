//! Example: discover a `workspace.blood` workspace and plan the
//! tag-only rows (M8, ADR-0064).
//!
//! Run: `cargo run -p halyard-eco-blood --example scan_blood`
//!
//! Every Blood row is tag-only with the repository-root tag template
//! `v{version}`: the manifest `version:` row is optional and not
//! maintained in the real libraries, one repository tag releases the
//! whole workspace, and there is no registry publish decision. Internal
//! edges are the workspace-proven ones (a no-source dep naming a
//! member, a `.Path` resolving to a member root).

use halyard_core::EcosystemAdapter;
use halyard_core::discover::DiscoverCtx;
use halyard_eco_blood::BloodAdapter;

const WORKSPACE: &str = r#"Workspace {
    members: ["glotte", "glotte.data", "glotte.cli"]
    toolchain: "0.0.25"
}
"#;

const GLOTTE: &str = r#"Package {
    name: "glotte"
    version: "0.1.0"
    deps: [
        Dep { name: "glotte.data", caps: [] }
        Dep { name: "decimal", source: .Blood, caps: [] }
    ]
}
"#;

const GLOTTE_DATA: &str = r#"Package {
    name: "glotte.data"
    version: "0.1.0"
    caps: []
}
"#;

const GLOTTE_CLI: &str = r#"Package {
    name: "glotte.cli"
    version: "0.1.0"
    deps: [
        Dep { name: "glotte", source: .Path { path: "../glotte" }, caps: [] }
    ]
}
"#;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut ctx = DiscoverCtx::new();
    ctx.insert_file("workspace.blood", WORKSPACE.as_bytes().to_vec());
    ctx.insert_file("glotte/package.blood", GLOTTE.as_bytes().to_vec());
    ctx.insert_file("glotte.data/package.blood", GLOTTE_DATA.as_bytes().to_vec());
    ctx.insert_file("glotte.cli/package.blood", GLOTTE_CLI.as_bytes().to_vec());

    let rows = BloodAdapter::new().discover(&ctx)?;
    for row in &rows {
        println!(
            "package {:?} root {:?} tag template {:?} changelog {:?} publishable {}",
            row.name,
            row.root,
            row.tag_template
                .as_ref()
                .map(halyard_core::package::TagTemplate::as_str),
            row.changelog,
            row.publishable,
        );
        println!(
            "  manifest version: {:?} (tag-only — the repository tag carries it)",
            row.version
        );
        for dep in &row.deps {
            println!(
                "  dep {:?} {} internal={}",
                dep.name,
                String::from_utf8_lossy(&dep.raw),
                dep.internal
            );
        }
    }

    let file = halyard_core::package::RelPath::new("glotte/package.blood")
        .ok_or("the fixture path is normalized")?;
    let patches = [halyard_core::plan::PlanPatch {
        start: 0,
        end: 4,
        text: "name".to_owned(),
    }];
    match BloodAdapter::new().edit_versions(&file, b"Package { name: \"glotte\" }\n", &patches) {
        Ok(_) => println!("edit seam accepted a patch — unexpected"),
        Err(failure) => println!("edit seam fails closed: {}", failure.code()),
    }
    Ok(())
}
