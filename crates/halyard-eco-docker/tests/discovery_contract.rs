//! The M8 `Docker image tags` cell's discovery contract
//! (`docs/HALYARD_ARCHITECTURE.md` §17 YEAR 2, M8 row — *"More
//! ecosystems"*, the `Docker image tags` cell — the next listed cell
//! after the shipped `generic` half (ADR-0062), gate *"each:
//! discover/edit/publish/resume tests + replay on 2 real repos"*;
//! VERIFIED grammar in `docs/research/docker-image-tags.md`).
//!
//! This is the plan's acceptance criterion pinned as code: a `Dockerfile`
//! discovers as a docker row — the version site is the OCI-documented
//! version annotation (`org.opencontainers.image.version`, *"version of
//! the packaged software"*, *"version MAY be Semantic
//! versioning-compatible"* — only semver-parseable spellings are
//! canonical per ADR-0056's discipline), carried by the Dockerfile
//! reference's `LABEL` instruction (*"The LABEL instruction adds
//! metadata to an image. A LABEL is a key-value pair."* — several pairs
//! may ride one instruction). A `FROM` row *"initializes a new build
//! stage and sets the base image"* — its tag is the **base** image's
//! version, never this package's, so it is consumed unmodeled and never
//! an edit site. Docker's own override rule (*"If a label already exists
//! but with a different value, the most-recently-applied value overrides
//! any previously-set value"*) makes the LAST version label the row's
//! site; superseded rows warn. The identity chain (ADR-0063 D2) is the
//! OCI title label → the containing directory (the documented build
//! context) → the manifest path; a row whose name is a valid Docker
//! repository and whose version is a valid Docker tag carries
//! `publishable = true` (the `docker build`/`docker push` argv arm
//! exists, ADR-0063 continued) and no dependency grammar.

use halyard_core::EcosystemAdapter;
use halyard_core::discover::{DiscoverCtx, DiscoverError, ManifestFormat, RawVersionSource};
use halyard_core::package::Ecosystem;
use halyard_eco_docker::DockerAdapter;

/// Builds a context from `(path, body)` fixture files.
fn ctx_with(files: &[(&str, &str)]) -> DiscoverCtx {
    let mut ctx = DiscoverCtx::new();
    for (path, body) in files {
        assert!(ctx.insert_file(path, body.as_bytes().to_vec()), "{path}");
    }
    ctx
}

/// The canonical root Dockerfile: an OCI title naming the image and an
/// OCI version label carrying a semver — the documented shapes.
const ROOT_DOCKERFILE: &str = "# syntax=docker/dockerfile:1\n\
FROM alpine:3.20\n\
LABEL org.opencontainers.image.title=\"squid-image\"\n\
LABEL org.opencontainers.image.version=\"1.2.3\"\n\
CMD [\"/app/squid\"]\n";

/// The canonical root: one `Dockerfile` with the OCI pair set.
#[test]
fn a_root_dockerfile_discovers_as_one_docker_row() -> Result<(), DiscoverError> {
    let ctx = ctx_with(&[("Dockerfile", ROOT_DOCKERFILE)]);
    let rows = DockerAdapter::new().discover(&ctx)?;
    assert_eq!(rows.len(), 1, "one Dockerfile is one row");
    let row = rows.first().expect("one row");
    assert_eq!(row.name, "squid-image", "the OCI title is the identity");
    assert_eq!(row.ecosystem, Ecosystem::Docker);
    assert_eq!(row.manifest, "Dockerfile");
    assert_eq!(row.root, "", "the root Dockerfile's context is the root");
    assert_eq!(
        row.version.as_ref().expect("canonical version").to_string(),
        "1.2.3"
    );
    assert_eq!(row.version_source, RawVersionSource::Local);
    let site = row
        .version_site
        .as_ref()
        .expect("the version label is a site");
    assert_eq!(site.file.as_str(), "Dockerfile");
    let span = site.spans.first().copied().expect("one value span");
    // The span covers the label's quoted value's inner bytes.
    let value = &ctx
        .file("Dockerfile")
        .expect("fixture bytes")
        .get(span.start as usize..span.end as usize)
        .expect("the fixture span is in bounds");
    assert_eq!(value, b"1.2.3", "the span is the label value's inner span");
    assert!(
        row.publishable,
        "a valid repository name and tag is publishable via docker build/push"
    );
    assert!(row.deps.is_empty(), "no dependency grammar");
    assert!(row.tag_template.is_none() && row.changelog.is_none());
    Ok(())
}

/// An image name outside the Docker repository grammar (an uppercase
/// OCI title) stays unpublishable — the probe never sends an invalid
/// name.
#[test]
fn an_invalid_repository_name_stays_unpublishable() -> Result<(), DiscoverError> {
    let ctx = ctx_with(&[(
        "Dockerfile",
        "FROM alpine:3.20\nLABEL org.opencontainers.image.title=\"Squid Image\"\n\
         LABEL org.opencontainers.image.version=\"1.2.3\"\n",
    )]);
    let rows = DockerAdapter::new().discover(&ctx)?;
    let row = rows.first().expect("one row");
    assert_eq!(row.name, "Squid Image");
    assert!(
        !row.publishable,
        "an invalid repository name is never published"
    );
    Ok(())
}

/// The identity chain: a Dockerfile with no OCI title falls back to the
/// containing directory's name (the documented build context), and the
/// root Dockerfile falls back to its manifest path.
#[test]
fn the_identity_chain_falls_through_directory_then_path() -> Result<(), DiscoverError> {
    let ctx = ctx_with(&[
        (
            "Dockerfile",
            "FROM alpine\nLABEL org.opencontainers.image.version=\"1.0.0\"\n",
        ),
        (
            "services/api/Dockerfile",
            "FROM alpine\nLABEL org.opencontainers.image.version=\"2.0.0\"\n",
        ),
    ]);
    let mut rows = DockerAdapter::new().discover(&ctx)?;
    rows.sort_by(|a, b| a.name.cmp(&b.name));
    assert_eq!(rows.len(), 2, "each Dockerfile is one row");
    assert_eq!(
        rows.first().expect("a row").name,
        "Dockerfile",
        "a nameless root Dockerfile rides the manifest path"
    );
    assert_eq!(
        rows.last().expect("a row").name,
        "api",
        "a nameless nested Dockerfile rides the containing directory"
    );
    Ok(())
}

/// A base-image tag is never the version site: `FROM app:1.2.3` names
/// the base image (the reference's *"sets the base image"*), the OCI
/// version label is the row's version and site.
#[test]
fn a_from_tag_is_never_the_version_site() -> Result<(), DiscoverError> {
    let body = "FROM registry.internal/base:9.9.9\n\
LABEL org.opencontainers.image.version=\"0.3.0\"\n";
    let ctx = ctx_with(&[("Dockerfile", body)]);
    let rows = DockerAdapter::new().discover(&ctx)?;
    let row = rows.first().expect("one row");
    assert_eq!(
        row.version.as_ref().expect("the label wins").to_string(),
        "0.3.0",
        "the FROM tag is the base image's version, never this package's"
    );
    let site = row.version_site.as_ref().expect("the label is the site");
    let span = site.spans.first().copied().expect("one span");
    let value = &ctx
        .file("Dockerfile")
        .expect("fixture bytes")
        .get(span.start as usize..span.end as usize)
        .expect("the fixture span is in bounds");
    assert_eq!(
        value, b"0.3.0",
        "the edit site aims at the label, not the FROM tag"
    );
    Ok(())
}

/// Docker's documented override rule: a label *"already exists but with
/// a different value"* → *"the most-recently-applied value overrides any
/// previously-set value"* — the LAST version label is the site, the
/// superseded rows warn.
#[test]
fn the_last_version_label_overrides_and_earlier_rows_warn() -> Result<(), DiscoverError> {
    let body = "FROM alpine\n\
LABEL org.opencontainers.image.version=\"1.0.0\"\n\
LABEL org.opencontainers.image.version=\"1.1.0\"\n";
    let ctx = ctx_with(&[("Dockerfile", body)]);
    let rows = DockerAdapter::new().discover(&ctx)?;
    let row = rows.first().expect("one row");
    assert_eq!(
        row.version.as_ref().expect("the override wins").to_string(),
        "1.1.0",
        "the most-recently-applied value overrides"
    );
    assert!(
        row.warnings
            .iter()
            .any(|w| w.code == "superseded-version-label"),
        "the superseded row is observable: {:?}",
        row.warnings
    );
    Ok(())
}

/// A non-semver label value is recognized-but-non-canonical (the
/// ADR-0056 discipline): warned, no version, no edit site, never
/// rewritten.
#[test]
fn a_non_semver_label_value_is_warned_and_never_a_site() -> Result<(), DiscoverError> {
    let body = "FROM alpine\n\
LABEL org.opencontainers.image.version=\"1.2\"\n";
    let ctx = ctx_with(&[("Dockerfile", body)]);
    let rows = DockerAdapter::new().discover(&ctx)?;
    let row = rows.first().expect("one row");
    assert!(
        row.version.is_none(),
        "a two-component spelling never pairs"
    );
    assert!(row.version_site.is_none(), "no site — never rewritten");
    assert!(
        row.warnings
            .iter()
            .any(|w| w.code == "non-canonical-version"),
        "the spelling is observable: {:?}",
        row.warnings
    );
    Ok(())
}

/// A Dockerfile with no version label warns `no-version` and carries no
/// site (the package is treated as unpublished).
#[test]
fn a_dockerfile_without_a_version_label_warns_no_version() -> Result<(), DiscoverError> {
    let ctx = ctx_with(&[("Dockerfile", "FROM alpine\nCMD [\"/app\"]\n")]);
    let rows = DockerAdapter::new().discover(&ctx)?;
    let row = rows.first().expect("one row");
    assert!(row.version.is_none() && row.version_site.is_none());
    assert!(row.warnings.iter().any(|w| w.code == "no-version"));
    Ok(())
}

/// The scanner rides the documented format rules: instructions are not
/// case-sensitive, comments are removed, and a LABEL may carry several
/// `key=value` pairs with quoted values over line continuations.
#[test]
fn the_lexer_rides_the_documented_format_rules() -> Result<(), DiscoverError> {
    let body = "# a comment line\n\
from alpine as build\n\
RUN make all \\\n\
    --jobs 4\n\
# another comment\n\
LABEL org.opencontainers.image.title = \"pooled\" \\\n\
      org.opencontainers.image.version = \"2.3.0\"\n";
    let ctx = ctx_with(&[("Dockerfile", body)]);
    let rows = DockerAdapter::new().discover(&ctx)?;
    let row = rows.first().expect("one row");
    assert_eq!(
        row.name, "pooled",
        "lowercase instructions and continuations parse"
    );
    assert_eq!(
        row.version
            .as_ref()
            .expect("the pooled label wins")
            .to_string(),
        "2.3.0",
        "the label's value rides the multi-pair continued instruction"
    );
    Ok(())
}

/// A non-UTF-8 Dockerfile refuses (`E-DISC-MANIFEST` at the
/// `Dockerfile` format).
#[test]
fn a_non_utf8_dockerfile_refuses_manifest_format_dockerfile() {
    let mut ctx = DiscoverCtx::new();
    assert!(ctx.insert_file("Dockerfile", vec![0xff, 0xfe]));
    let error = DockerAdapter::new()
        .discover(&ctx)
        .expect_err("non-UTF-8 refuses");
    match error {
        DiscoverError::Manifest {
            file,
            format,
            message,
            ..
        } => {
            assert_eq!(file, "Dockerfile");
            assert_eq!(format, ManifestFormat::Dockerfile);
            assert!(
                message.contains("UTF-8"),
                "the refusal names the grammar: {message}"
            );
        }
        other => panic!("a manifest refusal: {other:?}"),
    }
}

/// The adapter is a per-file row builder (§6.1): colliding fallback
/// identities both emit, and the orchestrator's per-ecosystem duplicate
/// check (`E-DISC-DUPLICATE`, §6.3) is the refusal — pinned end-to-end
/// by `halyard-cli/tests/cli_docker.rs`.
#[test]
fn colliding_fallback_identities_emit_per_file() -> Result<(), DiscoverError> {
    let ctx = ctx_with(&[
        ("services/a/Dockerfile", "FROM alpine\n"),
        ("workers/a/Dockerfile", "FROM alpine\n"),
    ]);
    let rows = DockerAdapter::new().discover(&ctx)?;
    assert_eq!(rows.len(), 2, "each Dockerfile emits");
    assert_eq!(
        rows.first().expect("a row").name,
        rows.last().expect("a row").name,
        "the fallback identity collides — the orchestrator refuses"
    );
    Ok(())
}

/// Suffixed manifest variants (`Dockerfile.<suffix>`, `<stem>.Dockerfile`)
/// are candidates too, and the variant's discriminator qualifies the
/// directory-derived identity so two manifests in one directory never
/// collide.
#[test]
fn suffixed_variants_discover_with_disambiguated_names() -> Result<(), DiscoverError> {
    let ctx = ctx_with(&[
        (
            "services/api/Dockerfile",
            "FROM alpine\nLABEL org.opencontainers.image.version=\"1.0.0\"\n",
        ),
        (
            "services/api/Dockerfile.dev",
            "FROM alpine\nLABEL org.opencontainers.image.version=\"1.1.0\"\n",
        ),
        (
            "services/api/worker.Dockerfile",
            "FROM alpine\nLABEL org.opencontainers.image.version=\"1.2.0\"\n",
        ),
        ("services/api/README.md", "not a manifest\n"),
        ("services/api/notes.txt", "not a manifest\n"),
        ("services/api/Dockerfile.notes.bak", "FROM alpine\n"),
    ]);
    let mut rows = DockerAdapter::new().discover(&ctx)?;
    rows.sort_by(|a, b| a.name.cmp(&b.name));
    assert_eq!(rows.len(), 4, "three variants plus the literal Dockerfile");
    assert_eq!(
        rows.iter().map(|row| row.name.as_str()).collect::<Vec<_>>(),
        vec!["api", "api.dev", "api.notes.bak", "api.worker"]
    );
    let dev = rows
        .iter()
        .find(|row| row.name == "api.dev")
        .expect("the dev variant");
    assert_eq!(
        dev.version.as_ref().map(std::string::ToString::to_string),
        Some("1.1.0".to_owned())
    );
    assert_eq!(dev.manifest, "services/api/Dockerfile.dev");
    Ok(())
}

/// A root-level variant has no context directory to qualify: it keeps
/// its manifest path as the identity. The literal `Dockerfile` keeps
/// its existing identity chain.
#[test]
fn a_root_variant_rides_its_manifest_path() -> Result<(), DiscoverError> {
    let ctx = ctx_with(&[
        (
            "Dockerfile.prod",
            "FROM alpine\nLABEL org.opencontainers.image.version=\"2.0.0\"\n",
        ),
        (
            "app.Dockerfile",
            "FROM alpine\nLABEL org.opencontainers.image.version=\"2.1.0\"\n",
        ),
    ]);
    let mut rows = DockerAdapter::new().discover(&ctx)?;
    rows.sort_by(|a, b| a.name.cmp(&b.name));
    assert_eq!(rows.len(), 2);
    assert_eq!(rows.first().expect("a row").name, "Dockerfile.prod");
    assert_eq!(rows.last().expect("a row").name, "app.Dockerfile");
    Ok(())
}

/// The OCI title label still wins over the variant discriminator: a
/// titled variant is named by its title.
#[test]
fn a_titled_variant_uses_the_title_label() -> Result<(), DiscoverError> {
    let ctx = ctx_with(&[(
        "services/api/Dockerfile.dev",
        "FROM alpine\nLABEL org.opencontainers.image.title=\"api-dev\"\n\
         LABEL org.opencontainers.image.version=\"1.1.0\"\n",
    )]);
    let rows = DockerAdapter::new().discover(&ctx)?;
    assert_eq!(rows.len(), 1);
    assert_eq!(rows.first().expect("a row").name, "api-dev");
    Ok(())
}

/// An unquoted bare label value running to the end of the line (the
/// `LABEL org.opencontainers.image.version=${harbor_version}` form
/// Harbor's exporter manifest carries) parses: the span closes one byte
/// past the last value byte, the value is non-canonical and warned.
#[test]
fn a_bare_value_running_to_the_line_end_parses() -> Result<(), DiscoverError> {
    let ctx = ctx_with(&[(
        "Dockerfile",
        "FROM scratch\nARG harbor_version=dev\nLABEL org.opencontainers.image.version=${harbor_version}",
    )]);
    let rows = DockerAdapter::new().discover(&ctx)?;
    let row = rows.first().expect("one row");
    assert_eq!(row.name, "Dockerfile");
    assert!(row.version.is_none(), "the interpolation is not canonical");
    assert!(!row.publishable);
    assert!(
        row.warnings
            .iter()
            .any(|warning| warning.code == "non-canonical-version"),
        "the bare value warns non-canonical-version: {:?}",
        row.warnings
    );
    Ok(())
}

/// A same-stage `ARG` default resolves an exact `$VAR` / `${VAR}` label
/// value: the version is the default's value and the edit site is the
/// default's own span (rewriting it keeps the reference intact).
#[test]
fn a_same_stage_arg_default_resolves_the_version_label() -> Result<(), DiscoverError> {
    let body =
        "FROM alpine:3.20\nARG VERSION=1.2.3\nLABEL org.opencontainers.image.version=$VERSION\n";
    let ctx = ctx_with(&[("Dockerfile", body)]);
    let rows = DockerAdapter::new().discover(&ctx)?;
    let row = rows.first().expect("one row");
    assert_eq!(
        row.version.as_ref().expect("canonical version").to_string(),
        "1.2.3"
    );
    let site = row
        .version_site
        .as_ref()
        .expect("the arg default is a site");
    let span = site.spans.first().copied().expect("one span");
    assert_eq!(&body[span.start as usize..span.end as usize], "1.2.3");
    assert_eq!(
        site.file.as_str(),
        "Dockerfile",
        "the edit site is the Dockerfile"
    );
    Ok(())
}

/// The `${VAR}` spelling resolves the same way, and an `ARG` without a
/// default (or one declared in another stage) leaves the value
/// unresolved and non-canonical.
#[test]
fn an_unresolved_arg_reference_stays_non_canonical() -> Result<(), DiscoverError> {
    let body = "FROM alpine AS build\nARG VERSION=1.2.3\nFROM alpine\n\
                LABEL org.opencontainers.image.version=${VERSION}\n";
    let ctx = ctx_with(&[("Dockerfile", body)]);
    let rows = DockerAdapter::new().discover(&ctx)?;
    let row = rows.first().expect("one row");
    assert!(
        row.version.is_none(),
        "an unrelated stage's ARG is out of scope"
    );
    assert!(
        row.warnings
            .iter()
            .any(|warning| warning.code == "non-canonical-version"),
        "the unresolved reference warns: {:?}",
        row.warnings
    );
    Ok(())
}

/// A label in a stage the final image is not based on is dropped and
/// warned; labels in a stage the final `FROM` chain reaches count.
#[test]
fn labels_follow_the_stage_reachability_rule() -> Result<(), DiscoverError> {
    let unreachable = "FROM alpine AS build\n\
                       LABEL org.opencontainers.image.version=\"1.0.0\"\n\
                       FROM alpine\n";
    let ctx = ctx_with(&[("Dockerfile", unreachable)]);
    let rows = DockerAdapter::new().discover(&ctx)?;
    let row = rows.first().expect("one row");
    assert!(
        row.version.is_none(),
        "the intermediate stage's label never reaches the final image"
    );
    assert!(
        row.warnings
            .iter()
            .any(|warning| warning.code == "unreachable-stage-label"),
        "the dropped label warns: {:?}",
        row.warnings
    );

    let reachable = "FROM alpine AS base\n\
                     LABEL org.opencontainers.image.version=\"1.0.0\"\n\
                     FROM base\n";
    let ctx = ctx_with(&[("Dockerfile", reachable)]);
    let rows = DockerAdapter::new().discover(&ctx)?;
    let row = rows.first().expect("one row");
    assert_eq!(
        row.version.as_ref().expect("canonical version").to_string(),
        "1.0.0",
        "a stage the final FROM chain reaches carries its label"
    );
    Ok(())
}

/// A global `ARG` before the first `FROM` is inherited by a value-less
/// redeclaration inside the stage (the reference's documented form).
#[test]
fn a_global_arg_is_inherited_by_a_stage_redeclaration() -> Result<(), DiscoverError> {
    let body = "ARG VERSION=2.0.0\nFROM alpine\nARG VERSION\n\
                LABEL org.opencontainers.image.version=\"${VERSION}\"\n";
    let ctx = ctx_with(&[("Dockerfile", body)]);
    let rows = DockerAdapter::new().discover(&ctx)?;
    let row = rows.first().expect("one row");
    assert_eq!(
        row.version.as_ref().expect("canonical version").to_string(),
        "2.0.0"
    );
    Ok(())
}

/// A `FROM` row with a `--platform=…` flag parses (the token carries an
/// `=`, which must not stall the tokenizer).
#[test]
fn a_platform_flagged_from_row_parses() -> Result<(), DiscoverError> {
    let body = "FROM --platform=$BUILDPLATFORM golang:1.22 AS build\n\
                RUN go build ./...\n\
                FROM --platform=linux/amd64 alpine:3.20\n\
                LABEL org.opencontainers.image.version=\"1.2.3\"\n";
    let ctx = ctx_with(&[("Dockerfile", body)]);
    let rows = DockerAdapter::new().discover(&ctx)?;
    let row = rows.first().expect("one row");
    assert_eq!(
        row.version.as_ref().expect("canonical version").to_string(),
        "1.2.3"
    );
    Ok(())
}

/// An `ARG` row with an empty or unrepresentable default is consumed as
/// no default — it never fails the whole manifest.
#[test]
fn an_empty_arg_default_never_fails_the_manifest() -> Result<(), DiscoverError> {
    let body = "FROM alpine\nARG VERSION=\n\
                LABEL org.opencontainers.image.version=\"1.2.3\"\n";
    let ctx = ctx_with(&[("Dockerfile", body)]);
    let rows = DockerAdapter::new().discover(&ctx)?;
    let row = rows.first().expect("one row");
    assert_eq!(
        row.version.as_ref().expect("canonical version").to_string(),
        "1.2.3"
    );
    Ok(())
}

/// An `ARG` declared in a stage is inherited by stages based on it, and
/// stage names match case-insensitively.
#[test]
fn a_stage_inherits_its_base_stage_args_and_names_ignore_case() -> Result<(), DiscoverError> {
    let body = "FROM alpine AS Builder\n\
                ARG VERSION=1.2.3\n\
                FROM builder AS final\n\
                LABEL org.opencontainers.image.version=$VERSION\n";
    let ctx = ctx_with(&[("Dockerfile", body)]);
    let rows = DockerAdapter::new().discover(&ctx)?;
    let row = rows.first().expect("one row");
    assert_eq!(
        row.version.as_ref().expect("canonical version").to_string(),
        "1.2.3",
        "the base stage's ARG default is inherited"
    );
    Ok(())
}

/// A value-less redeclaration in a derived stage keeps the inherited
/// base-stage default instead of hiding it.
#[test]
fn a_valueless_redeclaration_keeps_the_inherited_default() -> Result<(), DiscoverError> {
    let body = "FROM alpine AS base\n\
                ARG VERSION=1.0.0\n\
                FROM base AS mid\n\
                ARG VERSION\n\
                LABEL org.opencontainers.image.version=$VERSION\n";
    let ctx = ctx_with(&[("Dockerfile", body)]);
    let rows = DockerAdapter::new().discover(&ctx)?;
    let row = rows.first().expect("one row");
    assert_eq!(
        row.version.as_ref().expect("canonical version").to_string(),
        "1.0.0"
    );
    Ok(())
}
