//! Registry existence-probe contract tests (§13 step 2, M5.1): the
//! `Registry` seam over the forge's `HttpTransport`, exercised offline
//! through the scripted `MemoryTransport`. Pins the three contracts the
//! publisher (M5.2) depends on:
//!
//! * **§13 step 2 idempotent resume** — `published(name, version)` is a
//!   pure probe: `404` ⇒ not published, a matching version row ⇒
//!   published, everything else fail-closed (`E-REG-*`);
//! * **the VERIFIED URL grammar** — the crates.io sparse-index prefix
//!   scheme (Cargo Book "Index files", verified live against
//!   index.crates.io) and the npm packument endpoint (verified live
//!   against registry.npmjs.org, including unencoded scoped names);
//! * **§13 step 3 visibility wait** — deterministic backoff (no jitter,
//!   the ADR-0015 I3-deviation convention), bounded by the policy, with
//!   the sleep sequence observable.

use std::sync::Arc;
use std::time::Duration;

use halyard_forge::transport::{HttpRequest, HttpResponse, MemoryTransport};
use halyard_registry::{
    CratesIo, DockerHub, MavenCentral, Npm, Nuget, PubDev, PyPi, Registry, RegistrySleeper,
    RubyGems, VisibilityPolicy, wait_until_visible,
};

type BoxError = Box<dyn std::error::Error>;

fn response(status: u16, body: &str) -> HttpResponse {
    HttpResponse {
        status,
        headers: Vec::new(),
        body: body.to_owned(),
    }
}

/// A sleeper that records the requested delays (the observable the
/// backoff tests assert against).
#[derive(Default)]
struct RecordedSleeper {
    delays_ms: std::sync::Mutex<Vec<u128>>,
}

impl RecordedSleeper {
    fn recorded_ms(&self) -> Vec<u128> {
        self.delays_ms
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }
}

impl RegistrySleeper for RecordedSleeper {
    fn sleep(&self, delay: Duration) {
        self.delays_ms
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .push(delay.as_millis());
    }
}

#[test]
fn sparse_index_paths_follow_the_verified_prefix_scheme() -> Result<(), BoxError> {
    // Cargo Book "Index files", verified live against index.crates.io
    // (serde served at se/rd/serde, log at 3/l/log, missing crate 404).
    let cases = [
        ("a", "1/a"),
        ("ab", "2/ab"),
        ("log", "3/l/log"),
        ("cargo", "ca/rg/cargo"),
        ("serde", "se/rd/serde"),
        ("halyard", "ha/ly/halyard"),
    ];
    for (name, path) in cases {
        assert_eq!(CratesIo::index_path(name)?, path, "prefix rule for {name}");
    }
    Ok(())
}

#[test]
fn sparse_index_paths_fail_closed_on_invalid_names() -> Result<(), BoxError> {
    let invalid = ["", "serde/", "se/r/d", "has space", "serde.crate"];
    for name in invalid {
        let error = CratesIo::index_path(name).expect_err("an invalid crate name must fail closed");
        assert_eq!(error.code(), "E-REG-NAME", "{name:?}");
    }
    // The index filename is lowercased (Cargo Book: "the index filenames
    // are in lowercase") — an uppercase name probes the lowercase path.
    assert_eq!(CratesIo::index_path("Serde")?, "se/rd/serde");
    Ok(())
}

#[test]
fn cratesio_probe_reads_the_version_lines() -> Result<(), BoxError> {
    let transport = MemoryTransport::new();
    transport.enqueue(response(
        200,
        concat!(
            r#"{"name":"serde","vers":"0.0.0","yanked":false}"#,
            "\n",
            r#"{"name":"serde","vers":"1.0.210","yanked":false}"#,
            "\n",
        ),
    ));
    let registry = CratesIo::with_index_base(Arc::new(transport.clone()), "https://index.test");
    assert!(registry.published("serde", "1.0.210")?);
    let sent: &[HttpRequest] = &transport.sent();
    assert_eq!(sent.len(), 1);
    let sent = sent.first().unwrap_or_else(|| unreachable!("len == 1"));
    assert_eq!(sent.method, "GET");
    assert_eq!(sent.url, "https://index.test/se/rd/serde");
    Ok(())
}

#[test]
fn cratesio_probe_404_means_not_published() -> Result<(), BoxError> {
    // §13 step 2: the sparse index 404s a package that was never
    // published (verified live) — the resume path reads it as "not
    // published yet", not an error.
    let transport = MemoryTransport::new();
    transport.enqueue(response(404, ""));
    let registry = CratesIo::with_index_base(Arc::new(transport), "https://index.test");
    assert!(!registry.published("zzzzz-not-a-crate", "0.1.0")?);
    Ok(())
}

#[test]
fn cratesio_probe_absent_version_row_is_not_published() -> Result<(), BoxError> {
    // The package exists but the requested version is not among the
    // rows: not published (the visibility-wait continuation state).
    let transport = MemoryTransport::new();
    transport.enqueue(response(200, r#"{"name":"serde","vers":"0.0.0"}"#));
    let registry = CratesIo::with_index_base(Arc::new(transport), "https://index.test");
    assert!(!registry.published("serde", "1.0.210")?);
    Ok(())
}

#[test]
fn cratesio_probe_garbage_lines_fail_closed() {
    // A foreign body (HTML error page, truncated JSON) is never read as
    // "not published" — that would double-publish (§13). Fail closed.
    let transport = MemoryTransport::new();
    transport.enqueue(response(200, "<html>registry maintenance</html>"));
    let registry = CratesIo::with_index_base(Arc::new(transport), "https://index.test");
    let error = registry
        .published("serde", "1.0.210")
        .expect_err("garbage body");
    assert_eq!(error.code(), "E-REG-PROTOCOL");
}

#[test]
fn cratesio_probe_transport_failure_is_io() {
    let transport = MemoryTransport::new();
    transport.enqueue_failure(halyard_forge::ForgeError::Transport {
        reason: "connection refused".to_owned(),
    });
    let registry = CratesIo::with_index_base(Arc::new(transport), "https://index.test");
    let error = registry
        .published("serde", "1.0.210")
        .expect_err("transport failure");
    assert_eq!(error.code(), "E-REG-IO");
}

#[test]
fn npm_probe_reads_the_packument_versions_map() -> Result<(), BoxError> {
    // The packument shape verified live: `versions` maps version
    // strings to objects; scoped names ride the URL unencoded.
    let transport = MemoryTransport::new();
    let packument = r#"{"_id":"@angular/common","dist-tags":{"latest":"19.0.0"},"versions":{"18.1.0":{"name":"@angular/common"},"19.0.0":{"name":"@angular/common"}}}"#;
    transport.enqueue(response(200, packument));
    transport.enqueue(response(200, packument));
    let registry = Npm::with_registry_base(Arc::new(transport.clone()), "https://registry.test");
    assert!(registry.published("@angular/common", "19.0.0")?);
    let sent: &[HttpRequest] = &transport.sent();
    assert_eq!(
        sent.first().map(|r| r.url.as_str()),
        Some("https://registry.test/@angular/common")
    );
    assert!(!registry.published("@angular/common", "20.0.0")?);
    Ok(())
}

#[test]
fn npm_probe_404_means_not_published_and_garbage_fails_closed() -> Result<(), BoxError> {
    let transport = MemoryTransport::new();
    transport.enqueue(response(404, "Not Found"));
    transport.enqueue(response(200, "gateway timeout body, not json"));
    let registry = Npm::with_registry_base(Arc::new(transport), "https://registry.test");
    assert!(!registry.published("definitely-not-a-package", "1.0.0")?);
    let error = registry
        .published("definitely-not-a-package", "1.0.0")
        .expect_err("unparseable packument");
    assert_eq!(error.code(), "E-REG-PROTOCOL");
    Ok(())
}

#[test]
fn npm_probe_rejects_invalid_names() {
    let registry =
        Npm::with_registry_base(Arc::new(MemoryTransport::new()), "https://registry.test");
    for name in ["", "@scope-only", "has space", "a/b/c"] {
        let error = registry
            .published(name, "1.0.0")
            .expect_err("invalid npm name");
        assert_eq!(error.code(), "E-REG-NAME", "{name:?}");
    }
}

#[test]
fn visibility_wait_polls_with_deterministic_backoff() -> Result<(), BoxError> {
    // §13 step 3: poll until the version appears; the backoff doubles
    // from the base delay, capped at the max — no jitter (I3, the
    // ADR-0015 deviation convention). The observed sequence:
    // miss → 20 ms → hit, so exactly one sleep happened.
    let transport = MemoryTransport::new();
    transport.enqueue(response(404, ""));
    transport.enqueue(response(200, r#"{"name":"log","vers":"0.4.0"}"#));
    let registry = CratesIo::with_index_base(Arc::new(transport), "https://index.test");
    let sleeper = RecordedSleeper::default();
    let policy = VisibilityPolicy {
        max_polls: 4,
        base_delay: Duration::from_millis(20),
        max_delay: Duration::from_millis(160),
    };
    assert!(wait_until_visible(
        &registry, "log", "0.4.0", &policy, &sleeper
    )?);
    assert_eq!(sleeper.recorded_ms(), vec![20]);
    Ok(())
}

#[test]
fn visibility_wait_exhaustion_reports_not_visible() -> Result<(), BoxError> {
    // The wait is bounded: max_polls misses (each sleeping the capped
    // backoff) report Ok(false) — the publisher (M5.2) renders the skip;
    // nothing panics, nothing loops forever.
    let transport = MemoryTransport::new();
    for _ in 0..3 {
        transport.enqueue(response(404, ""));
    }
    let registry = CratesIo::with_index_base(Arc::new(transport), "https://index.test");
    let sleeper = RecordedSleeper::default();
    let policy = VisibilityPolicy {
        max_polls: 3,
        base_delay: Duration::from_millis(20),
        max_delay: Duration::from_millis(40),
    };
    assert!(!wait_until_visible(
        &registry, "log", "0.4.0", &policy, &sleeper
    )?);
    // Three probes, two sleeps between them: base doubling, capped.
    assert_eq!(sleeper.recorded_ms(), vec![20, 40]);
    Ok(())
}

// ---------------------------------------------------------------------------
// M8 step 2 (ADR-0056): the PyPI JSON-API probe — the same §13 step-2
// idempotent-resume contract at the PyPI grammar (VERIFIED live:
// `GET pypi.org/pypi/{name}/json` answers a `releases` map keyed by
// version; the per-version endpoint answers 200/404).
// ---------------------------------------------------------------------------

#[test]
fn pypi_probe_404_is_not_published() -> Result<(), BoxError> {
    let transport = MemoryTransport::new();
    transport.enqueue(response(404, "Not Found"));
    let registry = PyPi::with_registry_base(Arc::new(transport), "https://pypi.test");
    assert!(!registry.published("halyard-nope", "1.0.0")?);
    Ok(())
}

#[test]
fn pypi_probe_release_row_is_published() -> Result<(), BoxError> {
    let transport = MemoryTransport::new();
    transport.enqueue(response(
        200,
        r#"{"info": {"name": "uv"}, "releases": {"0.13.9": [{"url": "..."}]}}"#,
    ));
    let registry = PyPi::with_registry_base(Arc::new(transport), "https://pypi.test");
    assert!(registry.published("uv", "0.13.9")?);
    Ok(())
}

#[test]
fn pypi_probe_missing_row_is_not_published() -> Result<(), BoxError> {
    let transport = MemoryTransport::new();
    transport.enqueue(response(
        200,
        r#"{"info": {"name": "uv"}, "releases": {"0.13.9": []}}"#,
    ));
    let registry = PyPi::with_registry_base(Arc::new(transport), "https://pypi.test");
    assert!(!registry.published("uv", "0.14.0")?);
    Ok(())
}

#[test]
fn pypi_probe_url_grammar_is_the_json_api() -> Result<(), BoxError> {
    let transport = MemoryTransport::new();
    let registry = PyPi::with_registry_base(Arc::new(transport), "https://pypi.test");
    assert_eq!(registry.probe_url("uv")?, "https://pypi.test/pypi/uv/json");
    // Normalized names ride the URL verbatim (the PyPA identity uv and
    // PyPI match on); a name outside the grammar never reaches the wire.
    let transport = MemoryTransport::new();
    let registry = PyPi::with_registry_base(Arc::new(transport), "https://pypi.test");
    let error = registry.probe_url("bad name").expect_err("invalid name");
    assert_eq!(error.code(), "E-REG-NAME");
    Ok(())
}

#[test]
fn pypi_probe_non_json_answer_fails_closed() {
    let transport = MemoryTransport::new();
    transport.enqueue(response(200, "<html>502</html>"));
    let registry = PyPi::with_registry_base(Arc::new(transport), "https://pypi.test");
    let error = registry.published("uv", "0.13.9").expect_err("must fail");
    assert_eq!(error.code(), "E-REG-PROTOCOL");
}

// The nuget.org flat-container probe (the §17 M8 `NuGet` cell's
// recorded-open probe arm, ADR-0059): the VERIFIED `PackageBaseAddress`
// grammar (`docs/research/nuget-grammars.md` §11 —
// `GET {@id}/{LOWER_ID}/index.json`, *"If the package source has no
// versions of the provided package ID, a 404 status code is returned"*,
// *"The strings in the `versions` array are all lowercased, normalized
// NuGet version strings"*; the sample base
// `https://api.nuget.org/v3-flatcontainer/`).
#[test]
fn nuget_probe_urls_follow_the_verified_flat_container_grammar() -> Result<(), BoxError> {
    let transport = MemoryTransport::new();
    transport.enqueue(response(200, r#"{"versions":["13.0.3"]}"#));
    let registry = Nuget::new(Arc::new(transport.clone()));
    assert!(registry.published("Newtonsoft.Json", "13.0.3")?);
    let sent: &[HttpRequest] = &transport.sent();
    let sent = sent.first().ok_or("the probe sent one request")?;
    assert_eq!(sent.method, "GET");
    assert_eq!(
        sent.url, "https://api.nuget.org/v3-flatcontainer/newtonsoft.json/index.json",
        "the id is lowercased per the documented LOWER_ID rule"
    );
    Ok(())
}

#[test]
fn nuget_probe_404_means_not_published_and_versions_mean_published() -> Result<(), BoxError> {
    // §13 step 2: the flat container 404s a package id with no versions
    // (the documented response contract) — the resume path reads it as
    // "not published yet", not an error.
    let transport = MemoryTransport::new();
    transport.enqueue(response(404, ""));
    let registry = Nuget::new(Arc::new(transport));
    assert!(!registry.published("absent.pkg", "1.0.0")?);
    Ok(())
}

#[test]
fn nuget_probe_absent_version_row_is_not_published() -> Result<(), BoxError> {
    // The id exists but the requested version is not among the rows
    // (the visibility-wait continuation state).
    let transport = MemoryTransport::new();
    transport.enqueue(response(200, r#"{"versions":["9.0.1"]}"#));
    let registry = Nuget::new(Arc::new(transport));
    assert!(!registry.published("newtonsoft.json", "13.0.3")?);
    Ok(())
}

#[test]
fn nuget_probe_refuses_uninterpretable_documents_fail_closed() {
    let transport = MemoryTransport::new();
    transport.enqueue(response(200, "not json"));
    let registry = Nuget::new(Arc::new(transport));
    let error = registry
        .published("broken.pkg", "1.0.0")
        .expect_err("garbage refuses");
    assert_eq!(error.code(), "E-REG-PROTOCOL", "{error}");
}

#[test]
fn nuget_probe_invalid_names_never_reach_the_wire() {
    let transport = MemoryTransport::new();
    let registry = Nuget::new(Arc::new(transport));
    assert!(registry.published("", "1.0.0").is_err());
    assert!(registry.published("has space", "1.0.0").is_err());
}

#[test]
fn rubygems_probe_hits_the_documented_v2_version_endpoint() -> Result<(), BoxError> {
    let transport = MemoryTransport::new();
    transport.enqueue(response(200, r#"{"name":"rack","version":"3.0.0"}"#));
    let registry = RubyGems::new(Arc::new(transport.clone()));
    assert!(registry.published("rack", "3.0.0")?);
    let sent: &[HttpRequest] = &transport.sent();
    let sent = sent.first().ok_or("the probe sent one request")?;
    assert_eq!(sent.method, "GET");
    assert_eq!(
        sent.url,
        "https://rubygems.org/api/v2/rubygems/rack/versions/3.0.0.json"
    );
    Ok(())
}

#[test]
fn rubygems_probe_404_means_not_published() -> Result<(), BoxError> {
    let transport = MemoryTransport::new();
    transport.enqueue(response(404, ""));
    let registry = RubyGems::new(Arc::new(transport));
    assert!(!registry.published("rack", "99.99.99")?);
    Ok(())
}

#[test]
fn rubygems_probe_invalid_names_never_reach_the_wire() {
    let transport = MemoryTransport::new();
    let registry = RubyGems::new(Arc::new(transport));
    assert!(registry.published("", "1.0.0").is_err());
    assert!(registry.published("has space", "1.0.0").is_err());
    assert!(registry.published("rack/bad", "1.0.0").is_err());
}

#[test]
fn pub_dev_probe_hits_the_documented_package_endpoint() -> Result<(), BoxError> {
    let transport = MemoryTransport::new();
    transport.enqueue(response(
        200,
        r#"{"name":"http","versions":[{"version":"1.7.0"},{"version":"0.13.0"}]}"#,
    ));
    let registry = PubDev::new(Arc::new(transport.clone()));
    assert!(registry.published("http", "1.7.0")?);
    let sent: &[HttpRequest] = &transport.sent();
    let sent = sent.first().ok_or("the probe sent one request")?;
    assert_eq!(sent.method, "GET");
    assert_eq!(sent.url, "https://pub.dev/api/packages/http");
    Ok(())
}

#[test]
fn pub_dev_probe_absent_version_is_not_published() -> Result<(), BoxError> {
    let transport = MemoryTransport::new();
    transport.enqueue(response(
        200,
        r#"{"name":"http","versions":[{"version":"1.7.0"}]}"#,
    ));
    let registry = PubDev::new(Arc::new(transport));
    assert!(!registry.published("http", "9.9.9")?);
    Ok(())
}

#[test]
fn pub_dev_probe_404_means_not_published() -> Result<(), BoxError> {
    let transport = MemoryTransport::new();
    transport.enqueue(response(404, ""));
    let registry = PubDev::new(Arc::new(transport));
    assert!(!registry.published("absent_pkg", "1.0.0")?);
    Ok(())
}

#[test]
fn pub_dev_probe_refuses_uninterpretable_documents_fail_closed() {
    let transport = MemoryTransport::new();
    transport.enqueue(response(200, "not json"));
    let registry = PubDev::new(Arc::new(transport));
    let error = registry
        .published("http", "1.0.0")
        .expect_err("garbage refuses");
    assert_eq!(error.code(), "E-REG-PROTOCOL", "{error}");
}

#[test]
fn pub_dev_probe_invalid_names_never_reach_the_wire() {
    let transport = MemoryTransport::new();
    let registry = PubDev::new(Arc::new(transport.clone()));
    assert!(registry.published("", "1.0.0").is_err());
    assert!(registry.published("Upper", "1.0.0").is_err());
    assert!(registry.published("has space", "1.0.0").is_err());
    assert!(registry.published("a/b", "1.0.0").is_err());
    assert_eq!(transport.sent().len(), 0, "no request reaches the wire");
}

#[test]
fn docker_hub_probe_hits_the_documented_namespace_tag_endpoint() -> Result<(), BoxError> {
    let transport = MemoryTransport::new();
    transport.enqueue(response(200, ""));
    let registry = DockerHub::new(Arc::new(transport.clone()));
    assert!(registry.published("library/hello-world", "latest")?);
    let sent: &[HttpRequest] = &transport.sent();
    let sent = sent.first().ok_or("the probe sent one request")?;
    assert_eq!(sent.method, "HEAD");
    assert_eq!(
        sent.url,
        "https://hub.docker.com/v2/namespaces/library/repositories/hello-world/tags/latest"
    );
    Ok(())
}

#[test]
fn docker_hub_probe_resolves_an_unqualified_name_to_library() -> Result<(), BoxError> {
    let transport = MemoryTransport::new();
    transport.enqueue(response(200, ""));
    let registry = DockerHub::new(Arc::new(transport.clone()));
    assert!(registry.published("api.dev", "1.1.0")?);
    let sent: &[HttpRequest] = &transport.sent();
    let sent = sent.first().ok_or("the probe sent one request")?;
    assert_eq!(
        sent.url,
        "https://hub.docker.com/v2/namespaces/library/repositories/api.dev/tags/1.1.0"
    );
    Ok(())
}

#[test]
fn docker_hub_probe_404_means_not_published() -> Result<(), BoxError> {
    let transport = MemoryTransport::new();
    transport.enqueue(response(404, ""));
    let registry = DockerHub::new(Arc::new(transport));
    assert!(!registry.published("library/hello-world", "99.99.99")?);
    Ok(())
}

#[test]
fn docker_hub_probe_refuses_other_statuses_fail_closed() {
    let transport = MemoryTransport::new();
    transport.enqueue(response(429, ""));
    let registry = DockerHub::new(Arc::new(transport));
    let error = registry
        .published("library/hello-world", "latest")
        .expect_err("a 429 refuses");
    assert_eq!(error.code(), "E-REG-PROTOCOL", "{error}");
}

#[test]
fn docker_hub_probe_invalid_names_never_reach_the_wire() {
    let transport = MemoryTransport::new();
    let registry = DockerHub::new(Arc::new(transport.clone()));
    assert!(registry.published("", "1.0.0").is_err());
    assert!(registry.published("Upper/Case", "1.0.0").is_err());
    assert!(registry.published("a/b/c", "1.0.0").is_err());
    assert!(registry.published("api", "1.0.0+build").is_err());
    assert_eq!(transport.sent().len(), 0, "no request reaches the wire");
}

#[test]
fn maven_central_probe_hits_the_documented_repository_path() -> Result<(), BoxError> {
    let transport = MemoryTransport::new();
    transport.enqueue(response(200, "<project/>"));
    let registry = MavenCentral::new(Arc::new(transport.clone()), "junit");
    assert!(registry.published("junit", "4.13.2")?);
    let sent: &[HttpRequest] = &transport.sent();
    let sent = sent.first().ok_or("the probe sent one request")?;
    assert_eq!(sent.method, "GET");
    assert_eq!(
        sent.url,
        "https://repo1.maven.org/maven2/junit/junit/4.13.2/junit-4.13.2.pom"
    );
    Ok(())
}

#[test]
fn maven_central_probe_encodes_a_dotted_group_path() -> Result<(), BoxError> {
    let transport = MemoryTransport::new();
    transport.enqueue(response(404, ""));
    let registry = MavenCentral::new(Arc::new(transport.clone()), "org.example.lib");
    assert!(!registry.published("core", "1.0.0")?);
    let sent: &[HttpRequest] = &transport.sent();
    let sent = sent.first().ok_or("the probe sent one request")?;
    assert_eq!(
        sent.url,
        "https://repo1.maven.org/maven2/org/example/lib/core/1.0.0/core-1.0.0.pom"
    );
    Ok(())
}

#[test]
fn maven_central_probe_invalid_coordinates_never_reach_the_wire() {
    let transport = MemoryTransport::new();
    let registry = MavenCentral::new(Arc::new(transport), "org.example");
    assert!(registry.published("", "1.0.0").is_err());
    assert!(registry.published("has space", "1.0.0").is_err());
    assert!(registry.published("core", "1.0.0/bad").is_err());
    let bad_group = MavenCentral::new(Arc::new(MemoryTransport::new()), "org..bad/");
    assert!(bad_group.published("core", "1.0.0").is_err());
}

#[test]
fn pub_dev_probe_refuses_a_document_without_versions() {
    let transport = MemoryTransport::new();
    transport.enqueue(response(200, r#"{"name":"http"}"#));
    let registry = PubDev::new(Arc::new(transport));
    let error = registry
        .published("http", "1.0.0")
        .expect_err("no versions array refuses");
    assert_eq!(error.code(), "E-REG-PROTOCOL", "{error}");
}
