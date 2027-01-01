//! The registry existence-probe seam (M5.1, §13): "before each publish,
//! `published(pkg, version)` via registry" — the pure read half of the
//! publish engine, shipped ahead of the M5.2 publisher so the resume
//! contract is testable offline.
//!
//! Two adapters over the forge's [`HttpTransport`] (ADR-0013's
//! vocabulary — the registry owns no HTTP client; the runtime injects
//! the blocking `UreqTransport` from `halyard-forge-github`, tests
//! inject the scripted `MemoryTransport`):
//!
//! * [`CratesIo`] — the sparse index (`index.crates.io`, §13): one
//!   newline-delimited JSON file per package, one line per version, the
//!   version in `vers` (Cargo Book "Index files", verified live). The
//!   directory-prefix scheme (`1/a`, `2/ab`, `3/l/log`, `se/rd/serde`)
//!   is pinned by [`CratesIo::index_path`] tests.
//! * [`Npm`] — the packument document (`registry.npmjs.org/<name>`, §13
//!   "conditional GET"): a JSON object whose `versions` maps version
//!   strings to objects (verified live, including unencoded scoped
//!   names like `@angular/common`).
//! * [`PyPi`] — the `PyPI` JSON API (`pypi.org/pypi/<name>/json`, M8
//!   step 2, ADR-0056): a JSON object whose `releases` maps version
//!   strings to upload rows (verified live against pypi.org; the
//!   per-version endpoint answers 404 for an unpublished version).
//! * [`Nuget`] — the nuget.org flat container (the §17 M8 `NuGet` cell's
//!   probe arm, ADR-0059): `GET {base}/{LOWER_ID}/index.json` — the
//!   VERIFIED `PackageBaseAddress/3.0.0` grammar
//!   (`docs/research/nuget-grammars.md` §11; *"If the package source has
//!   no versions of the provided package ID, a 404 status code is
//!   returned"*; *"The strings in the `versions` array are all
//!   lowercased, normalized `NuGet` version strings"*), the sample base
//!   `https://api.nuget.org/v3-flatcontainer/`.
//!
//! Status semantics, fail-closed (§15.4 "errors teach"): a `404` means
//! *not published* (both registries 404 a missing package — verified
//! live); a `200` with the version present means *published*; a foreign
//! body or an unexpected status is `E-REG-PROTOCOL` (never silently
//! "not published" — that would double-publish); a transport failure is
//! `E-REG-IO`. An invalid package name never reaches the wire
//! (`E-REG-NAME`).
//!
//! The §13 step-3 visibility wait ([`wait_until_visible`]) polls
//! `published` with deterministic backoff — base doubling, capped, no
//! jitter (the I3 deviation ADR-0015 documents for the governor; the
//! same reasoning applies: identical inputs ⇒ identical wait behavior) —
//! bounded by the [`VisibilityPolicy`], the sleep sequence observable
//! through the injected [`RegistrySleeper`].
//!
//! Layer note: `registry → forge` (the transport vocabulary) and no
//! `halyard-core` dependency — the probe speaks plain names and
//! versions; the workspace vocabulary joins with the M5.2 publisher.

use std::sync::Arc;
use std::time::Duration;

use halyard_forge::transport::{HttpRequest, HttpTransport};

/// Registry probe failures (§15.4 `E-REG-*`; each variant has a page
/// under `docs/errors/`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RegistryError {
    /// The package name is not valid for the registry (`E-REG-NAME`):
    /// empty, carries a separator in the wrong place, whitespace, or a
    /// character the registry's grammar rejects. Fail-closed: an
    /// invalid name never reaches the wire.
    Name {
        /// What is wrong and what the grammar expects.
        message: String,
    },
    /// The probe could not reach the registry (`E-REG-IO`): the
    /// transport reported a connection-level failure (DNS, TLS,
    /// refused, timeout) or an unusable server outcome.
    Io {
        /// What the transport reported.
        message: String,
    },
    /// The registry answered something this client cannot interpret
    /// (`E-REG-PROTOCOL`): an unexpected status, a non-JSON body, a
    /// body missing the expected shape. Fail-closed by design — an
    /// unparseable answer is never read as "not published" (that would
    /// double-publish, §13).
    Protocol {
        /// What arrived instead of the expected shape.
        message: String,
    },
}

impl RegistryError {
    /// Stable §15.4 code of this error.
    pub fn code(&self) -> &'static str {
        match self {
            Self::Name { .. } => "E-REG-NAME",
            Self::Io { .. } => "E-REG-IO",
            Self::Protocol { .. } => "E-REG-PROTOCOL",
        }
    }
}

impl std::fmt::Display for RegistryError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Name { message } => write!(f, "[E-REG-NAME] {message}"),
            Self::Io { message } => write!(f, "[E-REG-IO] {message}"),
            Self::Protocol { message } => write!(f, "[E-REG-PROTOCOL] {message}"),
        }
    }
}

impl std::error::Error for RegistryError {}

impl From<halyard_forge::ForgeError> for RegistryError {
    fn from(error: halyard_forge::ForgeError) -> Self {
        Self::Io {
            message: error.to_string(),
        }
    }
}

/// The existence-probe seam (§13 step 2): one pure read per call —
/// "is this exact version visible on the registry right now?". The
/// M5.2 publisher consumes it for idempotent resume (I2) and for the
/// §13 step-3 visibility wait ([`wait_until_visible`]).
///
/// `Send + Sync` (M5.2): the publish engine runs independent targets of
/// one topological layer on scoped threads, so the injected clients are
/// shared across threads by construction. Both shipped impls already
/// satisfied the bound ([`CratesIo`]/[`Npm`] hold an
/// `Arc<dyn HttpTransport>`, which is `Send + Sync`).
pub trait Registry: Send + Sync {
    /// Whether `version` of `name` is visible on the registry.
    ///
    /// # Errors
    ///
    /// [`RegistryError::Name`] for an invalid package name (never sent
    /// to the wire), [`RegistryError::Io`] when the transport fails,
    /// [`RegistryError::Protocol`] for an uninterpretable response.
    fn published(&self, name: &str, version: &str) -> Result<bool, RegistryError>;
}

/// The crates.io sparse-index client (§13: "crates.io **sparse index**
/// `index.crates.io/<prefix>/<name>`"). One GET per probe; the file is
/// newline-delimited JSON with one line per published version (`vers`).
pub struct CratesIo {
    transport: Arc<dyn HttpTransport>,
    index_base: String,
}

impl CratesIo {
    /// A client over `transport` probing the real crates.io index.
    #[must_use]
    pub fn new(transport: Arc<dyn HttpTransport>) -> Self {
        Self::with_index_base(transport, "https://index.crates.io")
    }

    /// A client probing a different index base (contract tests, mirrors).
    #[must_use]
    pub fn with_index_base(transport: Arc<dyn HttpTransport>, index_base: &str) -> Self {
        Self {
            transport,
            index_base: index_base.trim_end_matches('/').to_owned(),
        }
    }

    /// The sparse-index path of `name` (Cargo Book "Index files",
    /// verified live): 1-char names under `1/`, 2-char under `2/`,
    /// 3-char under `3/<first>/`, everything else
    /// `<first-two>/<next-two>/<lowercased-name>` (`ca/rg/cargo`).
    ///
    /// # Errors
    ///
    /// [`RegistryError::Name`] when `name` is not a valid crate name
    /// (empty, separators in the wrong places, whitespace, or a
    /// character outside the crate-name grammar).
    pub fn index_path(name: &str) -> Result<String, RegistryError> {
        validate_crate_name(name)?;
        let lower = name.to_ascii_lowercase();
        let path = match lower.len() {
            1 => format!("1/{lower}"),
            2 => format!("2/{lower}"),
            3 => format!("3/{}/{}", &lower[..1], lower),
            _ => format!("{}/{}/{}", &lower[..2], &lower[2..4], lower),
        };
        Ok(path)
    }

    /// The absolute URL one probe fetches.
    ///
    /// # Errors
    ///
    /// [`RegistryError::Name`] for an invalid name.
    pub fn probe_url(&self, name: &str) -> Result<String, RegistryError> {
        Ok(format!("{}/{}", self.index_base, Self::index_path(name)?))
    }
}

impl Registry for CratesIo {
    fn published(&self, name: &str, version: &str) -> Result<bool, RegistryError> {
        let url = self.probe_url(name)?;
        let response = self.transport.execute(HttpRequest {
            method: "GET",
            url,
            headers: Vec::new(),
            body: None,
        })?;
        // Both registries 404 a missing package (verified live): the
        // §13 resume reads it as "not published", never an error.
        if response.status == 404 {
            return Ok(false);
        }
        if response.status != 200 {
            return Err(RegistryError::Protocol {
                message: format!(
                    "the sparse index answered {} for {name} (expected 200 or 404)",
                    response.status
                ),
            });
        }
        for line in response.body.lines() {
            if line.trim().is_empty() {
                continue;
            }
            let entry: serde_json::Value =
                serde_json::from_str(line).map_err(|e| RegistryError::Protocol {
                    message: format!("the sparse index sent a non-JSON line: {e}"),
                })?;
            if entry.get("vers").and_then(|v| v.as_str()) == Some(version) {
                return Ok(true);
            }
        }
        Ok(false)
    }
}

/// The npm packument client (§13: "npm `registry.npmjs.org/<name>`
/// conditional GET"). One GET per probe; the document's `versions`
/// object maps version strings to per-version objects.
pub struct Npm {
    transport: Arc<dyn HttpTransport>,
    registry_base: String,
}

impl Npm {
    /// A client over `transport` probing the real npm registry.
    #[must_use]
    pub fn new(transport: Arc<dyn HttpTransport>) -> Self {
        Self::with_registry_base(transport, "https://registry.npmjs.org")
    }

    /// A client probing a different registry base (contract tests,
    /// private mirrors).
    #[must_use]
    pub fn with_registry_base(transport: Arc<dyn HttpTransport>, registry_base: &str) -> Self {
        Self {
            transport,
            registry_base: registry_base.trim_end_matches('/').to_owned(),
        }
    }

    /// The packument URL of `name`. Scoped names ride the path
    /// **unencoded** (`registry.npmjs.org/@scope/name`) — verified live
    /// against registry.npmjs.org; stricter third-party mirrors that
    /// require the `%2f`-encoded form stay a documented gap (the
    /// research note records the VERIFY state).
    ///
    /// # Errors
    ///
    /// [`RegistryError::Name`] when `name` is not a valid npm package
    /// name (empty, more than one `/`, whitespace, a leading character
    /// outside the grammar).
    pub fn probe_url(&self, name: &str) -> Result<String, RegistryError> {
        validate_npm_name(name)?;
        let base = self.registry_base.as_str();
        Ok(format!("{base}/{name}"))
    }
}

impl Registry for Npm {
    fn published(&self, name: &str, version: &str) -> Result<bool, RegistryError> {
        let url = self.probe_url(name)?;
        let response = self.transport.execute(HttpRequest {
            method: "GET",
            url,
            headers: Vec::new(),
            body: None,
        })?;
        if response.status == 404 {
            return Ok(false);
        }
        if response.status != 200 {
            return Err(RegistryError::Protocol {
                message: format!(
                    "the registry answered {} for {name} (expected 200 or 404)",
                    response.status
                ),
            });
        }
        let document: serde_json::Value =
            serde_json::from_str(&response.body).map_err(|e| RegistryError::Protocol {
                message: format!("the packument is not JSON: {e}"),
            })?;
        let versions = document
            .get("versions")
            .ok_or_else(|| RegistryError::Protocol {
                message: "the packument carries no versions map".to_owned(),
            })?;
        Ok(versions.get(version).is_some())
    }
}

/// The `PyPI` JSON-API client (M8 step 2, §13, ADR-0056): one GET per
/// probe over `pypi.org/pypi/<name>/json` — the JSON document's
/// `releases` object maps version strings to upload rows (verified live
/// against pypi.org; `docs/research/pypi-uv-grammars.md` §7). The
/// contract mirrors [`Npm`]: `404` ⇒ not published, a matching release
/// row ⇒ published, everything else fail-closed (`E-REG-*`).
pub struct PyPi {
    transport: Arc<dyn HttpTransport>,
    registry_base: String,
}

impl PyPi {
    /// A client over `transport` probing the real `PyPI` JSON API.
    #[must_use]
    pub fn new(transport: Arc<dyn HttpTransport>) -> Self {
        Self::with_registry_base(transport, "https://pypi.org")
    }

    /// A client probing a different JSON-API base (contract tests,
    /// private mirrors).
    #[must_use]
    pub fn with_registry_base(transport: Arc<dyn HttpTransport>, registry_base: &str) -> Self {
        Self {
            transport,
            registry_base: registry_base.trim_end_matches('/').to_owned(),
        }
    }

    /// The JSON-API URL of `name` (the normalized `PyPA` identity — the
    /// caller passes the discovery-normalized name; the URL rides it
    /// verbatim, the same unencoded convention the npm probe records).
    ///
    /// # Errors
    ///
    /// [`RegistryError::Name`] when `name` is not a valid `PyPI` project
    /// name (empty, whitespace, or a character outside the
    /// name-normalization grammar) — the probe never sends an invalid
    /// name.
    pub fn probe_url(&self, name: &str) -> Result<String, RegistryError> {
        validate_pypi_name(name)?;
        let base = self.registry_base.as_str();
        Ok(format!("{base}/pypi/{name}/json"))
    }
}

impl Registry for PyPi {
    fn published(&self, name: &str, version: &str) -> Result<bool, RegistryError> {
        let url = self.probe_url(name)?;
        let response = self.transport.execute(HttpRequest {
            method: "GET",
            url,
            headers: Vec::new(),
            body: None,
        })?;
        if response.status == 404 {
            return Ok(false);
        }
        if response.status != 200 {
            return Err(RegistryError::Protocol {
                message: format!(
                    "the registry answered {} for {name} (expected 200 or 404)",
                    response.status
                ),
            });
        }
        let document: serde_json::Value =
            serde_json::from_str(&response.body).map_err(|e| RegistryError::Protocol {
                message: format!("the JSON API document is not JSON: {e}"),
            })?;
        let releases = document
            .get("releases")
            .ok_or_else(|| RegistryError::Protocol {
                message: "the JSON API document carries no releases map".to_owned(),
            })?;
        Ok(releases.get(version).is_some())
    }
}

/// The nuget.org flat-container client (the §17 M8 `NuGet` cell's
/// probe arm, ADR-0059): one GET per probe over the VERIFIED
/// `PackageBaseAddress/3.0.0` grammar (`docs/research/nuget-grammars.md`
/// §11) — `GET {base}/{LOWER_ID}/index.json`, the version list the
/// sample base `https://api.nuget.org/v3-flatcontainer/` answers
/// (*"If the package source has no versions of the provided package ID,
/// a 404 status code is returned"*; a 200 body is
/// `{"versions": [...]}` — *"The strings in the `versions` array are
/// all lowercased, normalized `NuGet` version strings"*). The contract
/// mirrors [`PyPi`]: `404` ⇒ not published, a matching version row ⇒
/// published, everything else fail-closed (`E-REG-*`).
pub struct Nuget {
    transport: Arc<dyn HttpTransport>,
    registry_base: String,
}

impl Nuget {
    /// A client over `transport` probing the real nuget.org flat
    /// container.
    #[must_use]
    pub fn new(transport: Arc<dyn HttpTransport>) -> Self {
        Self::with_registry_base(transport, "https://api.nuget.org/v3-flatcontainer")
    }

    /// A client probing a different flat-container base (contract
    /// tests, private feeds — the reference's base URL rule: the value
    /// "must be dynamically fetched from the service index"; the fixed
    /// nuget.org base is the plan contract's documented sample).
    #[must_use]
    pub fn with_registry_base(transport: Arc<dyn HttpTransport>, registry_base: &str) -> Self {
        Self {
            transport,
            registry_base: registry_base.trim_end_matches('/').to_owned(),
        }
    }

    /// The flat-container URL of `name` (the documented `LOWER_ID`
    /// rule: *"The package ID, lowercased using the rules implemented
    /// by .NET's `System.String.ToLowerInvariant()`"* — the caller
    /// passes the discovery identity; the URL rides the lowercased
    /// form).
    ///
    /// # Errors
    ///
    /// [`RegistryError::Name`] when `name` is not a valid `NuGet`
    /// package ID (empty, whitespace, or a character outside the ID
    /// grammar) — the probe never sends an invalid name.
    pub fn probe_url(&self, name: &str) -> Result<String, RegistryError> {
        validate_nuget_id(name)?;
        let base = self.registry_base.as_str();
        Ok(format!("{base}/{}/index.json", name.to_lowercase()))
    }
}

impl Registry for Nuget {
    fn published(&self, name: &str, version: &str) -> Result<bool, RegistryError> {
        let url = self.probe_url(name)?;
        let response = self.transport.execute(HttpRequest {
            method: "GET",
            url,
            headers: Vec::new(),
            body: None,
        })?;
        if response.status == 404 {
            return Ok(false);
        }
        if response.status != 200 {
            return Err(RegistryError::Protocol {
                message: format!(
                    "the registry answered {} for {name} (expected 200 or 404)",
                    response.status
                ),
            });
        }
        let document: serde_json::Value =
            serde_json::from_str(&response.body).map_err(|e| RegistryError::Protocol {
                message: format!("the flat-container document is not JSON: {e}"),
            })?;
        let versions = document
            .get("versions")
            .ok_or_else(|| RegistryError::Protocol {
                message: "the flat-container document carries no versions array".to_owned(),
            })?;
        let versions: Vec<String> =
            serde_json::from_value(versions.clone()).map_err(|e| RegistryError::Protocol {
                message: format!("the versions field is not an array of strings: {e}"),
            })?;
        // The rows are lowercased normalized strings (the documented
        // grammar); the plan contract's canonical `X.Y.Z` compares
        // lowercased — build metadata never reaches a row (the csproj
        // strategy refuses non-canonical spellings at discovery).
        let wanted = version.to_lowercase();
        Ok(versions.iter().any(|row| row == &wanted))
    }
}

/// The rubygems.org version client (the `RubyGems` cell's probe arm,
/// ADR-0061): one GET per probe over the documented RubyGems.org API
/// v2 endpoint `GET https://rubygems.org/api/v2/rubygems/<name>/versions/<version>.json`
/// (verified live: an existing gem version answers 200 with the version
/// object, a missing gem or version answers 404). The contract mirrors
/// [`Nuget`]: `404` => not published, `200` => published, everything
/// else fail-closed (`E-REG-*`).
pub struct RubyGems {
    transport: Arc<dyn HttpTransport>,
    registry_base: String,
}

impl RubyGems {
    /// A client over `transport` probing the real rubygems.org API.
    #[must_use]
    pub fn new(transport: Arc<dyn HttpTransport>) -> Self {
        Self::with_registry_base(transport, "https://rubygems.org")
    }

    /// A client probing a different API base (contract tests, private
    /// gem servers).
    #[must_use]
    pub fn with_registry_base(transport: Arc<dyn HttpTransport>, registry_base: &str) -> Self {
        Self {
            transport,
            registry_base: registry_base.trim_end_matches('/').to_owned(),
        }
    }

    /// The version endpoint URL of `name` at `version`.
    ///
    /// # Errors
    ///
    /// [`RegistryError::Name`] when `name` is not a valid gem name
    /// (empty, whitespace, `/`, or a character outside the gem-name
    /// grammar).
    pub fn probe_url(&self, name: &str, version: &str) -> Result<String, RegistryError> {
        validate_gem_name(name)?;
        let base = self.registry_base.as_str();
        Ok(format!(
            "{base}/api/v2/rubygems/{name}/versions/{version}.json"
        ))
    }
}

impl Registry for RubyGems {
    fn published(&self, name: &str, version: &str) -> Result<bool, RegistryError> {
        let url = self.probe_url(name, version)?;
        let response = self.transport.execute(HttpRequest {
            method: "GET",
            url,
            headers: Vec::new(),
            body: None,
        })?;
        if response.status == 404 {
            return Ok(false);
        }
        if response.status != 200 {
            return Err(RegistryError::Protocol {
                message: format!(
                    "the RubyGems API answered {} for {name} {version} (expected 200 or 404)",
                    response.status
                ),
            });
        }
        Ok(true)
    }
}

/// The pub.dev version client (the `Dart/pub` cell's probe arm,
/// ADR-0060 continued): one GET per probe over the Hosted Pub
/// Repository API V2 endpoint `GET https://pub.dev/api/packages/<name>`
/// (verified live: an existing package answers 200 with a JSON object
/// carrying a `versions` array of `{ "version": … }` rows; a missing
/// package answers 404). The contract mirrors [`Nuget`]: `404` => not
/// published, `200` with the version row => published, everything else
/// fail-closed (`E-REG-*`).
pub struct PubDev {
    transport: Arc<dyn HttpTransport>,
    registry_base: String,
}

impl PubDev {
    /// A client over `transport` probing the real pub.dev API.
    #[must_use]
    pub fn new(transport: Arc<dyn HttpTransport>) -> Self {
        Self::with_registry_base(transport, "https://pub.dev")
    }

    /// A client probing a different API base (contract tests).
    #[must_use]
    pub fn with_registry_base(transport: Arc<dyn HttpTransport>, registry_base: &str) -> Self {
        Self {
            transport,
            registry_base: registry_base.trim_end_matches('/').to_owned(),
        }
    }

    /// The package endpoint URL of `name`.
    ///
    /// # Errors
    ///
    /// [`RegistryError::Name`] when `name` is not a valid pub package
    /// name (lowercase ASCII letters, digits and underscores, starting
    /// with a letter or underscore).
    pub fn probe_url(&self, name: &str) -> Result<String, RegistryError> {
        let valid = !name.is_empty()
            && name
                .chars()
                .next()
                .is_some_and(|c| c.is_ascii_lowercase() || c == '_')
            && name
                .chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_');
        if !valid {
            return Err(RegistryError::Name {
                message: format!(
                    "{name:?} is not a valid pub package name (lowercase ASCII letters, digits and underscores, starting with a letter or underscore) — the probe never sends an invalid name"
                ),
            });
        }
        Ok(format!(
            "{}/api/packages/{name}",
            self.registry_base.as_str()
        ))
    }
}

impl Registry for PubDev {
    fn published(&self, name: &str, version: &str) -> Result<bool, RegistryError> {
        let url = self.probe_url(name)?;
        let response = self.transport.execute(HttpRequest {
            method: "GET",
            url,
            headers: Vec::new(),
            body: None,
        })?;
        if response.status == 404 {
            return Ok(false);
        }
        if response.status != 200 {
            return Err(RegistryError::Protocol {
                message: format!(
                    "the pub.dev API answered {} for {name} {version} (expected 200 or 404)",
                    response.status
                ),
            });
        }
        let document: serde_json::Value =
            serde_json::from_str(&response.body).map_err(|error| RegistryError::Protocol {
                message: format!("the pub.dev package document is not JSON: {error}"),
            })?;
        let rows = document
            .get("versions")
            .and_then(serde_json::Value::as_array)
            .ok_or_else(|| RegistryError::Protocol {
                message: "the pub.dev package document carries no versions array".to_owned(),
            })?;
        Ok(rows
            .iter()
            .any(|row| row.get("version").and_then(serde_json::Value::as_str) == Some(version)))
    }
}

/// The Docker Hub tag client (the `Docker image tags` cell's probe arm,
/// ADR-0063 continued): one HEAD per probe over the documented Docker
/// Hub API 2-beta route
/// `HEAD https://hub.docker.com/v2/namespaces/{namespace}/repositories/{repository}/tags/{tag}`
/// (*"Check repository tag"*; verified live: `library/hello-world:latest`
/// answers 200, a missing tag answers 404). An unqualified image name
/// resolves to the `library` namespace (the documented `docker.io/library`
/// default for unqualified names). The contract mirrors [`Nuget`]:
/// `404` => not published, `200` => published, everything else fail-closed
/// (`E-REG-*`).
pub struct DockerHub {
    transport: Arc<dyn HttpTransport>,
    registry_base: String,
}

impl DockerHub {
    /// A client over `transport` probing the real Docker Hub API.
    #[must_use]
    pub fn new(transport: Arc<dyn HttpTransport>) -> Self {
        Self::with_registry_base(transport, "https://hub.docker.com")
    }

    /// A client probing a different API base (contract tests).
    #[must_use]
    pub fn with_registry_base(transport: Arc<dyn HttpTransport>, registry_base: &str) -> Self {
        Self {
            transport,
            registry_base: registry_base.trim_end_matches('/').to_owned(),
        }
    }

    /// The tag endpoint URL of `name` at `version`.
    ///
    /// # Errors
    ///
    /// [`RegistryError::Name`] when `name` is not a valid Docker
    /// repository name, carries more than one `/` (the Hub path is
    /// `namespace/repository`), or `version` is not a valid Docker tag.
    pub fn probe_url(&self, name: &str, version: &str) -> Result<String, RegistryError> {
        let (namespace, repository) = split_docker_repository(name)?;
        if !valid_docker_tag(version) {
            return Err(RegistryError::Name {
                message: format!(
                    "{version:?} is not a valid Docker tag (up to 128 characters from [A-Za-z0-9_.-], not starting with '.' or '-') — the probe never sends an invalid tag"
                ),
            });
        }
        let base = self.registry_base.as_str();
        Ok(format!(
            "{base}/v2/namespaces/{namespace}/repositories/{repository}/tags/{version}"
        ))
    }
}

impl Registry for DockerHub {
    fn published(&self, name: &str, version: &str) -> Result<bool, RegistryError> {
        let url = self.probe_url(name, version)?;
        let response = self.transport.execute(HttpRequest {
            method: "HEAD",
            url,
            headers: Vec::new(),
            body: None,
        })?;
        if response.status == 404 {
            return Ok(false);
        }
        if response.status != 200 {
            return Err(RegistryError::Protocol {
                message: format!(
                    "the Docker Hub API answered {} for {name}:{version} (expected 200 or 404)",
                    response.status
                ),
            });
        }
        Ok(true)
    }
}

/// Splits a Docker repository name into the Hub's `(namespace,
/// repository)`: an unqualified name resolves to the `library` namespace
/// (the documented default), a qualified name must be exactly
/// `namespace/repository`.
fn split_docker_repository(name: &str) -> Result<(&str, &str), RegistryError> {
    if !valid_docker_repository(name) {
        return Err(RegistryError::Name {
            message: format!(
                "{name:?} is not a valid Docker repository name ('/'-separated components of lowercase ASCII letters, digits, '.', '_' and '-') — the probe never sends an invalid name"
            ),
        });
    }
    match name.split_once('/') {
        None => Ok(("library", name)),
        Some((namespace, repository)) => {
            if repository.contains('/') {
                return Err(RegistryError::Name {
                    message: format!(
                        "{name:?} carries more than one '/' — the Docker Hub path is namespace/repository"
                    ),
                });
            }
            Ok((namespace, repository))
        }
    }
}

/// The Docker repository-name grammar.
fn valid_docker_repository(name: &str) -> bool {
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

/// The Docker tag grammar.
fn valid_docker_tag(version: &str) -> bool {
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

/// Gem-name validation: ASCII letters/digits plus `.`, `_`, `-` (the
/// `RubyGems` name grammar), no whitespace or separators — the probe
/// never sends an invalid name.
fn validate_gem_name(name: &str) -> Result<(), RegistryError> {
    let valid = !name.is_empty()
        && !name.chars().any(char::is_whitespace)
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '_' || c == '-');
    if valid {
        Ok(())
    } else {
        Err(RegistryError::Name {
            message: format!(
                "{name:?} is not a valid `RubyGems` name (ASCII letters, digits, '.', '_' and \
                 '-') — the probe never sends an invalid name"
            ),
        })
    }
}

/// The Maven Central repository client (the Maven/Gradle cell's probe
/// arm, ADR-0058 continued): one GET per probe over the documented
/// repository layout
/// `GET https://repo1.maven.org/maven2/<group path>/<artifact>/<version>/<artifact>-<version>.pom`
/// (verified live: `junit:junit:4.13.2` answers 200 at
/// `junit/junit/4.13.2/junit-4.13.2.pom`; a missing artifact/version
/// answers 404). The contract mirrors [`Nuget`]: `404` => not published,
/// `200` => published, everything else fail-closed (`E-REG-*`).
///
/// The groupId is carried on the client (the publish router builds one
/// per target from the manifest's declared group) — Maven's coordinate
/// is the (group, artifact, version) triple, and the artifact is the
/// package `name` the [`Registry`] trait receives.
pub struct MavenCentral {
    transport: Arc<dyn HttpTransport>,
    repository_base: String,
    group: String,
}

impl MavenCentral {
    /// A client over `transport` probing the real Maven Central
    /// repository for `group`.
    #[must_use]
    pub fn new(transport: Arc<dyn HttpTransport>, group: &str) -> Self {
        Self::with_repository_base(transport, "https://repo1.maven.org/maven2", group)
    }

    /// A client probing a different repository base (contract tests,
    /// private mirrors).
    #[must_use]
    pub fn with_repository_base(
        transport: Arc<dyn HttpTransport>,
        repository_base: &str,
        group: &str,
    ) -> Self {
        Self {
            transport,
            repository_base: repository_base.trim_end_matches('/').to_owned(),
            group: group.to_owned(),
        }
    }

    /// The repository-path URL of `name` at `version` in `self.group`.
    ///
    /// # Errors
    ///
    /// [`RegistryError::Name`] when the group, artifact or version is
    /// empty, carries whitespace or a path separator, or contains a
    /// character outside the Maven coordinate grammar.
    pub fn probe_url(&self, name: &str, version: &str) -> Result<String, RegistryError> {
        validate_maven_coordinate(&self.group, "groupId")?;
        validate_maven_coordinate(name, "artifactId")?;
        validate_maven_version(version)?;
        let group_path = self.group.replace('.', "/");
        Ok(format!(
            "{}/{}/{}/{}/{name}-{version}.pom",
            self.repository_base, group_path, name, version
        ))
    }
}

impl Registry for MavenCentral {
    fn published(&self, name: &str, version: &str) -> Result<bool, RegistryError> {
        let url = self.probe_url(name, version)?;
        let response = self.transport.execute(HttpRequest {
            method: "GET",
            url,
            headers: Vec::new(),
            body: None,
        })?;
        if response.status == 404 {
            return Ok(false);
        }
        if response.status != 200 {
            return Err(RegistryError::Protocol {
                message: format!(
                    "the Maven Central repository answered {} for {}:{name}:{version} \
                     (expected 200 or 404)",
                    response.status, self.group
                ),
            });
        }
        Ok(true)
    }
}

/// Maven coordinate (groupId / artifactId) validation: ASCII letters,
/// digits, `.`, `_` and `-`, non-empty — the repository path never
/// carries whitespace or a separator.
fn validate_maven_coordinate(value: &str, what: &str) -> Result<(), RegistryError> {
    let valid = !value.is_empty()
        && !value.chars().any(char::is_whitespace)
        && value
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '_' || c == '-');
    if valid {
        Ok(())
    } else {
        Err(RegistryError::Name {
            message: format!(
                "{value:?} is not a valid Maven {what} (ASCII letters, digits, '.', '_' and \
                 '-') — the probe never sends an invalid coordinate"
            ),
        })
    }
}

/// Maven version validation: non-empty, no whitespace or path
/// separator (the version is a URL path segment).
fn validate_maven_version(version: &str) -> Result<(), RegistryError> {
    let valid = !version.is_empty()
        && !version.chars().any(char::is_whitespace)
        && version
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-' | '+'));
    if valid {
        Ok(())
    } else {
        Err(RegistryError::Name {
            message: format!("{version:?} is not a valid Maven version for the repository path"),
        })
    }
}

/// `NuGet` package-ID validation: ASCII letters/digits plus `.`, `-`,
/// `_` — the characters the flat-container `LOWER_ID` path segment can
/// carry; whitespace and empties never reach the wire.
fn validate_nuget_id(name: &str) -> Result<(), RegistryError> {
    let valid = !name.is_empty()
        && !name.chars().any(char::is_whitespace)
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '_' || c == '-');
    if valid {
        Ok(())
    } else {
        Err(RegistryError::Name {
            message: format!(
                "{name:?} is not a valid `NuGet` package ID (ASCII letters, digits, '.', '_' \
                 and '-') — the probe never sends an invalid name"
            ),
        })
    }
}

/// `PyPI` project-name validation (the name-normalization grammar, M8
/// step 2): ASCII letters/digits plus `.`, `_`, `-`, starting and ending
/// with a letter or number — the identity both uv and `PyPI` match on.
fn validate_pypi_name(name: &str) -> Result<(), RegistryError> {
    let valid = !name.is_empty()
        && !name.chars().any(char::is_whitespace)
        && name.chars().next().is_some_and(char::is_alphanumeric)
        && name.chars().last().is_some_and(char::is_alphanumeric)
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '_' || c == '-');
    if valid {
        Ok(())
    } else {
        Err(RegistryError::Name {
            message: format!(
                "{name:?} is not a valid `PyPI` project name (ASCII letters, digits, '.', '_'                  and '-', starting and ending with a letter or digit) — the probe never sends                  an invalid name"
            ),
        })
    }
}

/// The §13 step-3 visibility-wait policy: bounded polling with
/// deterministic backoff (no jitter — I3, the ADR-0015 deviation
/// convention). `max_polls × delays` bounds the wall clock; the M5.2
/// publisher renders exhaustion as an honest skip, never a guess.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VisibilityPolicy {
    /// Maximum number of `published` probes (the first probe + this
    /// many retries... exactly: at most `max_polls` probes total).
    pub max_polls: u32,
    /// The first retry's delay; each further retry doubles it.
    pub base_delay: Duration,
    /// The backoff cap (exponential growth stops here).
    pub max_delay: Duration,
}

/// The sleep effect of the visibility wait — injected so tests observe
/// the exact delay sequence (the injected clock/sleeper convention of
/// ADR-0015 — the forge governor's pair, textually referenced: the
/// registry crate does not depend on the forge governor). `Send + Sync`
/// (M5.2): the publish engine waits inside per-target scoped threads.
pub trait RegistrySleeper: Send + Sync {
    /// Sleeps (or records) one backoff delay.
    fn sleep(&self, delay: Duration);
}

/// The §13 step-3 visibility wait (pure control flow over any
/// [`Registry`]): probe → on a miss sleep the doubling-capped backoff →
/// probe again, at most `policy.max_polls` probes total. Returns
/// whether the version became visible. Errors propagate immediately (a
/// failing registry is not a "not yet visible").
///
/// # Errors
///
/// Whatever [`Registry::published`] raises.
pub fn wait_until_visible(
    registry: &dyn Registry,
    name: &str,
    version: &str,
    policy: &VisibilityPolicy,
    sleeper: &dyn RegistrySleeper,
) -> Result<bool, RegistryError> {
    let mut delay = policy.base_delay;
    for poll in 0..policy.max_polls {
        if poll > 0 {
            sleeper.sleep(delay);
            delay = delay.saturating_mul(2).min(policy.max_delay);
        }
        if registry.published(name, version)? {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Crate-name validation (§13, the Cargo Book grammar): ASCII letters,
/// digits, `-` and `_`; must start with a letter. The index path
/// lowercases (Cargo Book: "the index filenames are in lowercase").
fn validate_crate_name(name: &str) -> Result<(), RegistryError> {
    let valid = !name.is_empty()
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
        && name.chars().next().is_some_and(|c| c.is_ascii_alphabetic());
    if valid {
        Ok(())
    } else {
        Err(RegistryError::Name {
            message: format!(
                "{name:?} is not a valid crate name (ASCII letters, digits, '-' and '_', \
                 starting with a letter) — the probe never sends an invalid name"
            ),
        })
    }
}

/// npm-name validation (the registry's package grammar): unscoped
/// `name` or scoped `@scope/name` — exactly one `/` when scoped, both
/// halves non-empty, no whitespace, and a bare `@name` (no slash) is
/// not a package name.
fn validate_npm_name(name: &str) -> Result<(), RegistryError> {
    let valid = !name.is_empty()
        && !name.chars().any(char::is_whitespace)
        && match name.split_once('/') {
            Some((scope, pkg)) => {
                scope.starts_with('@') && scope.len() > 1 && !pkg.is_empty() && !pkg.contains('/')
            }
            None => {
                !name.starts_with('@') && name.chars().next().is_some_and(char::is_alphanumeric)
            }
        };
    if valid {
        Ok(())
    } else {
        Err(RegistryError::Name {
            message: format!(
                "{name:?} is not a valid npm package name (name or @scope/name, no \
                 whitespace) — the probe never sends an invalid name"
            ),
        })
    }
}
