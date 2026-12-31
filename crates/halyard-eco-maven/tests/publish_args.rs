//! The Maven/Gradle publish argv grammar contract (ADR-0058
//! continued): `mvn deploy` and `gradle publish`, and their documented
//! dry forms (`mvn package` — the build half, since deploy has no
//! documented dry form; `gradle publish --dry-run` — the documented
//! `-m` global option).

use halyard_eco_maven::{gradle_publish_args, mvn_deploy_args};

#[test]
fn mvn_live_argv_is_the_documented_deploy_goal() {
    assert_eq!(mvn_deploy_args(false), vec!["deploy"]);
}

#[test]
fn mvn_dry_argv_is_the_documented_package_phase() {
    assert_eq!(mvn_deploy_args(true), vec!["package"]);
}

#[test]
fn gradle_live_argv_is_the_documented_publish_task() {
    assert_eq!(gradle_publish_args(false), vec!["publish"]);
}

#[test]
fn gradle_dry_argv_is_the_documented_dry_run_flag() {
    assert_eq!(gradle_publish_args(true), vec!["publish", "--dry-run"]);
}

#[test]
fn neither_argv_carries_a_credential() {
    for args in [
        mvn_deploy_args(false),
        mvn_deploy_args(true),
        gradle_publish_args(false),
        gradle_publish_args(true),
    ] {
        assert!(
            args.iter().all(|arg| !arg.contains("token")
                && !arg.contains("password")
                && !arg.contains("api-key")
                && !arg.contains("--key")),
            "argv atoms never carry credentials: {args:?}"
        );
    }
}
