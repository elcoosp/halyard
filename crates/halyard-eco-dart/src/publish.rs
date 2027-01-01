//! The `dart pub publish` argv table (the §17 M8 `Dart/pub` cell's
//! recorded-open argv arm, ADR-0060 continued), from the publishing
//! guide (`docs/research/dart-pub-grammars.md` §4):
//!
//! - the publish step: `dart pub publish --force` — the guide's own
//!   command (*"Use the `dart pub publish` command to publish your
//!   package"*) with the non-interactive `--force` flag (the command
//!   normally asks for confirmation; an unattended engine spawn has no
//!   terminal to answer the prompt).
//! - the dry forecast: `dart pub publish --dry-run` — the guide's own
//!   testing command (*"To test how `dart pub publish` will work, you
//!   can perform a dry run: `$ dart pub publish --dry-run`"*), which
//!   verifies the package and lists the files without uploading.
//!
//! pub.dev documents no token environment variable (only `PUB_CACHE`
//! and `PUB_HOSTED_URL`); the tool's own stored credentials govern, so
//! the auth seam stays absent (invariant I7). The rows are argv atoms
//! (I7).

/// The `dart` argv for one publish: `pub publish` live, with the
/// documented `--dry-run` in the dry forecast.
#[must_use]
pub fn dart_publish_args(dry: bool) -> Vec<String> {
    let mut args = vec!["pub".to_owned(), "publish".to_owned()];
    if dry {
        args.push("--dry-run".to_owned());
    } else {
        args.push("--force".to_owned());
    }
    args
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn live_argv_is_the_non_interactive_publish_command() {
        assert_eq!(
            dart_publish_args(false),
            vec!["pub", "publish", "--force"],
            "--force is the documented non-interactive flag"
        );
    }

    #[test]
    fn dry_argv_passes_the_documented_dry_run_flag() {
        assert_eq!(dart_publish_args(true), vec!["pub", "publish", "--dry-run"]);
    }
}
