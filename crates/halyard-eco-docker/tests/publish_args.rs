//! The Docker cell's publish argv contract (ADR-0063 continued): the
//! documented `docker build` / `docker push` grammar pinned as code.
//! `docker push` has no documented dry form, so the dry forecast runs
//! the build half only.

use halyard_eco_docker::publish::{
    docker_build_args, docker_push_args, image_reference, is_docker_repository_name, is_docker_tag,
};

#[test]
fn the_build_argv_is_the_documented_tag_and_context_form() {
    assert_eq!(
        docker_build_args("docker.io/squid-image:1.2.3", None, "."),
        vec!["build", "-t", "docker.io/squid-image:1.2.3", "."]
    );
}

#[test]
fn a_variant_manifest_rides_the_documented_file_flag() {
    assert_eq!(
        docker_build_args("docker.io/api.dev:1.2.3", Some("Dockerfile.dev"), "."),
        vec![
            "build",
            "-t",
            "docker.io/api.dev:1.2.3",
            "-f",
            "Dockerfile.dev",
            "."
        ]
    );
}

#[test]
fn the_push_argv_is_the_documented_name_tag_reference() {
    assert_eq!(
        docker_push_args("docker.io/squid-image:1.2.3"),
        vec!["push", "docker.io/squid-image:1.2.3"]
    );
}

#[test]
fn the_image_reference_carries_the_plan_registry() {
    assert_eq!(
        image_reference("docker.io", "squid-image", "1.2.3"),
        "docker.io/squid-image:1.2.3"
    );
}

#[test]
fn the_repository_and_tag_grammars_fail_closed() {
    assert!(is_docker_repository_name("squid-image"));
    assert!(is_docker_repository_name("myorg/squid-image"));
    assert!(!is_docker_repository_name("SquidImage"));
    assert!(!is_docker_repository_name("a b"));
    assert!(is_docker_tag("1.2.3"));
    assert!(!is_docker_tag("1.2.3+build"));
}
