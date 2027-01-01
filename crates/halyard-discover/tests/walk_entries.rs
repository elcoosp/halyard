//! The manifest walk's entry classification (M10 scale): the walk reads
//! the directory entry's file type instead of re-statting every path,
//! which must not change what counts as a manifest — a symlinked
//! manifest is still followed (the old `path.is_file()` behaviour).

#[cfg(unix)]
use halyard_discover::{DiscoverInput, discover_repo};

#[cfg(unix)]
type BoxError = Box<dyn std::error::Error>;

#[cfg(unix)]
#[test]
fn a_symlinked_package_manifest_is_still_discovered() -> Result<(), BoxError> {
    let dir = tempfile::tempdir()?;
    let root = dir.path();
    std::fs::create_dir_all(root.join("packages/app"))?;
    std::fs::write(
        root.join("package.json"),
        "{\"name\":\"root\",\"private\":true,\"workspaces\":[\"packages/*\"]}\n",
    )?;
    std::fs::write(
        root.join("packages/app/package.real.json"),
        "{\"name\":\"app\",\"version\":\"0.1.0\"}\n",
    )?;
    std::os::unix::fs::symlink("package.real.json", root.join("packages/app/package.json"))?;
    let discovery = discover_repo(root, &DiscoverInput::default())?;
    assert!(
        discovery.workspace.find_by_name("app").is_some(),
        "the symlinked manifest names the package"
    );
    Ok(())
}

/// The parallel manifest-read path (>= 128 manifests): a 200-crate
/// workspace discovers every crate, in deterministic order.
#[test]
fn a_large_workspace_reads_every_manifest_deterministically() -> Result<(), BoxError> {
    let dir = tempfile::tempdir()?;
    let root = dir.path();
    std::fs::create_dir_all(root.join("crates"))?;
    std::fs::write(
        root.join("Cargo.toml"),
        "[workspace]\nresolver = \"2\"\nmembers = [\"crates/*\"]\n",
    )?;
    for i in 0..200 {
        let crate_dir = root.join(format!("crates/p{i:03}"));
        std::fs::create_dir_all(crate_dir.join("src"))?;
        std::fs::write(
            crate_dir.join("Cargo.toml"),
            format!("[package]\nname = \"p{i:03}\"\nversion = \"0.1.0\"\nedition = \"2021\"\n"),
        )?;
        std::fs::write(crate_dir.join("src/lib.rs"), "pub const X: usize = 1;\n")?;
    }
    let first = discover_repo(root, &DiscoverInput::default())?;
    let second = discover_repo(root, &DiscoverInput::default())?;
    let names = |discovery: &halyard_discover::Discovery| -> Vec<String> {
        discovery
            .workspace
            .packages()
            .iter()
            .filter_map(|pkg| {
                discovery
                    .workspace
                    .interner()
                    .get(pkg.name)
                    .map(str::to_owned)
            })
            .collect()
    };
    let a = names(&first);
    let b = names(&second);
    assert_eq!(a.len(), 200, "every crate's manifest is discovered");
    assert_eq!(a, b, "the parallel read path keeps deterministic order");
    Ok(())
}
