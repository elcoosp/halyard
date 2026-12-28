//! Build script for the `halyard` binary: stamps the release version
//! into `HALYARD_VERSION`.
//!
//! The workspace manifests carry the `0.0.0` placeholder (halyard's own
//! release version is its git tag, §12); a shipped binary must still
//! answer `--version` with the tag it was built for. The release
//! workflow sets `HALYARD_RELEASE_VERSION` to `github.ref_name`, so the
//! stamped value is the tag without its leading `v`. A local build with
//! no variable falls back to the crate version.

fn main() {
    println!("cargo:rerun-if-env-changed=HALYARD_RELEASE_VERSION");
    let version = std::env::var("HALYARD_RELEASE_VERSION")
        .ok()
        .map(|raw| raw.trim().trim_start_matches('v').trim().to_owned())
        .filter(|value| !value.is_empty())
        .unwrap_or_else(|| env!("CARGO_PKG_VERSION").to_owned());
    println!("cargo:rustc-env=HALYARD_VERSION={version}");
}
