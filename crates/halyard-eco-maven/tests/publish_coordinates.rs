//! The Maven Central probe's coordinate source: a pom.xml's project
//! groupId (falling back to the parent's) + artifactId, and a Gradle
//! build file's literal `group = …` + the package name. A manifest
//! without coordinates fails closed (the probe never guesses a group).

use halyard_eco_maven::publish_coordinates;

#[test]
fn a_pom_yields_its_own_group_and_artifact() {
    let pom = r"<project>
  <modelVersion>4.0.0</modelVersion>
  <groupId>com.example</groupId>
  <artifactId>demo</artifactId>
  <version>1.2.3</version>
</project>";
    let (group, artifact) =
        publish_coordinates("pom.xml", pom.as_bytes(), "demo").expect("the coordinates resolve");
    assert_eq!(group, "com.example");
    assert_eq!(artifact, "demo");
}

#[test]
fn a_pom_inherits_the_parent_group() {
    let pom = r"<project>
  <parent>
    <groupId>com.example</groupId>
    <artifactId>aggregator</artifactId>
    <version>1.0.0</version>
  </parent>
  <artifactId>api</artifactId>
  <version>1.0.0</version>
</project>";
    let (group, artifact) = publish_coordinates("api/pom.xml", pom.as_bytes(), "api")
        .expect("the parent group resolves");
    assert_eq!(group, "com.example");
    assert_eq!(artifact, "api");
}

#[test]
fn a_gradle_build_yields_its_literal_group() {
    let build = "plugins {\n    id 'java'\n}\ngroup = 'org.example.lib'\nversion = '1.0.0'\n";
    let (group, artifact) = publish_coordinates("build.gradle", build.as_bytes(), "app")
        .expect("the coordinates resolve");
    assert_eq!(group, "org.example.lib");
    assert_eq!(artifact, "app");
}

#[test]
fn a_gradle_build_without_a_literal_group_fails_closed() {
    let build = "plugins {\n    id 'java'\n}\nversion = '1.0.0'\n";
    let err =
        publish_coordinates("build.gradle", build.as_bytes(), "app").expect_err("no group refuses");
    assert!(err.contains("group"), "{err}");
    let computed = "group = rootProject.group\nversion = '1.0.0'\n";
    assert!(publish_coordinates("build.gradle", computed.as_bytes(), "app").is_err());
}

#[test]
fn a_later_non_literal_group_clears_the_literal() {
    let build = "group = 'com.example.stale'\ngroup = findProperty('g')\nversion = '1.0.0'\n";
    assert!(
        publish_coordinates("build.gradle", build.as_bytes(), "app").is_err(),
        "the last assignment wins even when non-literal"
    );
}

#[test]
fn a_concatenated_group_expression_is_not_a_literal() {
    let build = "group = 'com.example' + '.sub'\nversion = '1.0.0'\n";
    assert!(
        publish_coordinates("build.gradle", build.as_bytes(), "app").is_err(),
        "a concatenated coordinate is computed, not literal"
    );
}

#[test]
fn a_nested_subprojects_group_does_not_belong_to_the_root() {
    let build = "subprojects {\n    group = 'com.example.sub'\n}\nversion = '1.0.0'\n";
    assert!(
        publish_coordinates("build.gradle", build.as_bytes(), "app").is_err(),
        "a nested block configures other projects"
    );
}

#[test]
fn a_root_build_file_without_a_settings_name_fails_closed() {
    let build = "group = 'com.example'\nversion = '1.0.0'\n";
    let err = publish_coordinates("build.gradle", build.as_bytes(), "build.gradle")
        .expect_err("the root artifact id is unknown");
    assert!(err.contains("rootProject.name"), "{err}");
}
