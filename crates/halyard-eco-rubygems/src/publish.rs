//! The `gem` publish argv table (the §17 M8 `RubyGems` cell's
//! recorded-open argv arm, ADR-0061 continued): the shell owns the
//! spawn, the adapter owns the grammar (`docs/research/rubygems-grammars.md`
//! §4, from the `RubyGems` publishing guide):
//!
//! - the build step: `gem build <gemspec>` — the documented
//!   `gem build GEMSPEC_FILE` command (the local packaging half; the
//!   artifact lands in the current directory as `<name>-<version>.gem`,
//!   the guide's own example `squid-utils-0.1.0.gem`).
//! - the push step: `gem push <name>-<version>.gem` — the guide's own
//!   command (`gem push squid-utils-0.1.0.gem`).
//!
//! The credential rides the documented `GEM_HOST_API_KEY` environment
//! variable through the auth seam (*"An API key used to authenticate
//! against the gem server instead of the key stored in
//! `~/.gem/credentials`"*) — the argv never carries it (I7). The push
//! has **no documented dry form**, so the dry forecast runs the build
//! half and no flag is invented (ADR-0033).
//!
//! The rows are argv atoms (I7).

/// The `gem build` step: the documented `gem build GEMSPEC_FILE`
/// command. `gemspec` is the manifest's file name relative to the
/// package root the shell spawns in.
#[must_use]
pub fn gem_build_args(gemspec: &str) -> Vec<String> {
    vec!["build".to_owned(), gemspec.to_owned()]
}

/// The `gem push` step for one release: the documented artifact name
/// (`<name>-<version>.gem` — the guide's `squid-utils-0.1.0.gem`
/// example).
#[must_use]
pub fn gem_push_args(package: &str, version: &str) -> Vec<String> {
    vec!["push".to_owned(), format!("{package}-{version}.gem")]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn build_argv_is_the_documented_gemspec_build() {
        assert_eq!(
            gem_build_args("squid.gemspec"),
            vec!["build", "squid.gemspec"]
        );
    }

    #[test]
    fn push_argv_is_the_documented_artifact_name() {
        assert_eq!(
            gem_push_args("squid-utils", "0.1.0"),
            vec!["push", "squid-utils-0.1.0.gem"]
        );
    }
}
