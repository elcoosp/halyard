//! The `gem` publish argv grammar contract (ADR-0061 continued):
//! `gem build <gemspec>` then `gem push <name>-<version>.gem` — the
//! `RubyGems` publishing guide's documented flow. No credential ever
//! rides the argv (invariant I7).

use halyard_eco_rubygems::{gem_build_args, gem_push_args};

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

#[test]
fn neither_argv_carries_a_credential() {
    for args in [
        gem_build_args("squid.gemspec"),
        gem_push_args("squid-utils", "0.1.0"),
    ] {
        assert!(
            args.iter().all(|arg| !arg.contains("token")
                && !arg.contains("password")
                && !arg.contains("--key")),
            "argv atoms never carry credentials: {args:?}"
        );
    }
}
