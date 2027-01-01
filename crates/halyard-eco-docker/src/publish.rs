//! The `docker` publish argv table (the §17 M8 `Docker image tags`
//! cell's recorded-open argv arm, ADR-0063 continued), from the Docker
//! CLI reference (`docs/research/docker-image-tags.md` §5):
//!
//! - the build step: `docker build -t <image> [-f <dockerfile>] .` —
//!   `docker buildx build [OPTIONS] PATH | URL | -` (*"Start a build"*),
//!   with `-t, --tag` (*"Image identifier (format:
//!   `[registry/]repository[:tag]`)"*) and `-f, --file` (*"Name of the
//!   Dockerfile (default: PATH/Dockerfile)"*). The shell spawns the
//!   build at the manifest's own directory, so the context is `.` and
//!   `-f` names a variant manifest; the literal `Dockerfile` needs no
//!   `-f` (it is the documented default).
//! - the push step: `docker push <image>` — the `docker image push`
//!   usage \[OPTIONS\] NAME\[:TAG\] (*"Upload an image to a registry"*).
//!
//! `docker push` has no documented dry form, so the dry forecast runs
//! the build half only and no flag is invented (ADR-0033). Credentials
//! are managed by `docker login` (*"Registry credentials are managed by
//! docker login"*) — no documented environment-variable grammar exists,
//! so the auth seam stays absent (the tool's own store governs; nothing
//! is invented, invariant I7). The rows are argv atoms (I7).

/// The image reference for one release: `<registry>/<package>:<version>`
/// (the documented `[registry/]repository[:tag]` tag format).
#[must_use]
pub fn image_reference(registry: &str, package: &str, version: &str) -> String {
    format!("{registry}/{package}:{version}")
}

/// The `docker build` argv: the tag, the variant Dockerfile when the
/// manifest is not the default `Dockerfile`, and the build context.
#[must_use]
pub fn docker_build_args(image: &str, dockerfile: Option<&str>, context: &str) -> Vec<String> {
    let mut args = vec!["build".to_owned(), "-t".to_owned(), image.to_owned()];
    if let Some(file) = dockerfile {
        args.push("-f".to_owned());
        args.push(file.to_owned());
    }
    args.push(context.to_owned());
    args
}

/// The `docker push` argv: the documented `NAME[:TAG]` reference.
#[must_use]
pub fn docker_push_args(image: &str) -> Vec<String> {
    vec!["push".to_owned(), image.to_owned()]
}

/// Whether `name` is a valid Docker repository name for the Docker Hub
/// registry arm: an optional single `namespace/` prefix followed by one
/// repository component of lowercase ASCII letters, digits, `.`, `_`
/// and `-`, each starting and ending with a letter or digit. An invalid
/// name (or an already-qualified reference with more than one `/`) is
/// never published or probed.
#[must_use]
pub fn is_docker_repository_name(name: &str) -> bool {
    !name.is_empty()
        && name.matches('/').count() <= 1
        && name.split('/').all(|component| {
            !component.is_empty()
                && component.len() <= 255
                && component
                    .chars()
                    .next()
                    .is_some_and(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
                && component
                    .chars()
                    .last()
                    .is_some_and(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
                && component.chars().all(|c| {
                    c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '.' | '_' | '-')
                })
                && !component.contains("..")
        })
}

/// Whether `version` is a valid Docker tag (the image-name reference
/// grammar: up to 128 characters from `[A-Za-z0-9_.-]`, not starting
/// with `.` or `-`). A semver build-metadata `+` is outside the tag
/// grammar and is refused.
#[must_use]
pub fn is_docker_tag(version: &str) -> bool {
    !version.is_empty()
        && version.len() <= 128
        && version
            .chars()
            .next()
            .is_some_and(|c| c.is_ascii_alphanumeric() || c == '_')
        && version
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '-'))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn build_argv_carries_the_tag_and_context() {
        assert_eq!(
            docker_build_args("docker.io/api:1.1.0", None, "."),
            vec!["build", "-t", "docker.io/api:1.1.0", "."]
        );
    }

    #[test]
    fn build_argv_names_a_variant_manifest() {
        assert_eq!(
            docker_build_args("docker.io/api.dev:1.1.0", Some("Dockerfile.dev"), "."),
            vec![
                "build",
                "-t",
                "docker.io/api.dev:1.1.0",
                "-f",
                "Dockerfile.dev",
                "."
            ]
        );
    }

    #[test]
    fn push_argv_is_the_documented_name_tag_reference() {
        assert_eq!(
            docker_push_args("docker.io/api:1.1.0"),
            vec!["push", "docker.io/api:1.1.0"]
        );
    }

    #[test]
    fn the_image_reference_joins_registry_package_and_tag() {
        assert_eq!(
            image_reference("docker.io", "api", "1.1.0"),
            "docker.io/api:1.1.0"
        );
    }

    #[test]
    fn repository_names_follow_the_image_name_grammar() {
        assert!(is_docker_repository_name("api"));
        assert!(is_docker_repository_name("api.dev"));
        assert!(is_docker_repository_name("myorg/my-api"));
        assert!(!is_docker_repository_name("a/b/c"));
        assert!(!is_docker_repository_name("Api"));
        assert!(!is_docker_repository_name("has space"));
        assert!(!is_docker_repository_name(""));
        assert!(!is_docker_repository_name("api..dev"));
        assert!(!is_docker_repository_name("-api"));
    }

    #[test]
    fn tags_follow_the_image_name_grammar() {
        assert!(is_docker_tag("1.1.0"));
        assert!(is_docker_tag("1.1.0-rc.1"));
        assert!(!is_docker_tag("1.1.0+build"));
        assert!(!is_docker_tag(""));
        assert!(!is_docker_tag(".hidden"));
    }
}
