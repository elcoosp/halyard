//! The Maven/Gradle publish argv table (the Maven/Gradle cell's
//! recorded-open argv arms, ADR-0058 continued): the shell owns the
//! spawn, the adapter owns the grammar.
//!
//! - **Maven (`mvn deploy`)**: the Apache Maven Deploy Plugin usage
//!   page documents the command (`mvn deploy` — *"the `deploy:deploy`
//!   Mojo"*). Credentials ride the tool's own `~/.m2/settings.xml`
//!   `<server>` entries (the deploy usage: *"The `id` still has to
//!   match a `<server/>` entry in `settings.xml` when the repository
//!   needs authentication"*) — no documented environment-variable
//!   grammar exists, so the auth seam stays absent (the tool's own
//!   store governs; nothing is invented, invariant I7). `mvn deploy`
//!   carries no documented dry form; the dry forecast runs the
//!   documented `package` lifecycle phase (the build half, no deploy
//!   goal) and no flag is invented.
//! - **Gradle (`publish`)**: the Maven Publish Plugin docs define the
//!   aggregate task — `publish` *"Depends on: All
//!   publishPubNamePublicationToRepoNameRepository tasks"*, *"An
//!   aggregate task that publishes all defined publications to all
//!   defined repositories"*. The Gradle command line documents `-m,
//!   --dry-run` (*"Run the builds with all task actions disabled"*),
//!   so the dry forecast passes `--dry-run` (no upload happens — the
//!   task actions are disabled). Credentials ride the tool's own
//!   `~/.gradle/gradle.properties`, again with no documented env
//!   grammar (auth seam absent).
//!
//! The rows are argv atoms (I7).

/// The `mvn` argv for one publish: live `deploy` (the deploy plugin's
/// documented command); dry `package` (the documented lifecycle phase
/// that builds the artifacts without the deploy goal — `mvn deploy`
/// has no documented dry form).
#[must_use]
pub fn mvn_deploy_args(dry: bool) -> Vec<String> {
    vec![if dry { "package" } else { "deploy" }.to_owned()]
}

/// The `gradle` argv for one publish: live `publish` (the maven-publish
/// plugin's aggregate task); dry `publish --dry-run` (the documented
/// `-m, --dry-run` global option — *"Run the builds with all task
/// actions disabled"*).
#[must_use]
pub fn gradle_publish_args(dry: bool) -> Vec<String> {
    let mut args = vec!["publish".to_owned()];
    if dry {
        args.push("--dry-run".to_owned());
    }
    args
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn live_mvn_is_the_bare_deploy_goal() {
        assert_eq!(mvn_deploy_args(false), vec!["deploy"]);
    }

    #[test]
    fn dry_mvn_is_the_package_phase() {
        assert_eq!(mvn_deploy_args(true), vec!["package"]);
    }

    #[test]
    fn live_gradle_is_the_bare_publish_task() {
        assert_eq!(gradle_publish_args(false), vec!["publish"]);
    }

    #[test]
    fn dry_gradle_passes_the_documented_dry_run_flag() {
        assert_eq!(gradle_publish_args(true), vec!["publish", "--dry-run"]);
    }
}
