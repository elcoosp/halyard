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
