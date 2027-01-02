//! The M9 plugin registry index (ADR-0076): a pure, offline-parseable
//! document listing the plugins a registry offers.
//!
//! ```json
//! {
//!   "schema": "halyard-plugins/v1",
//!   "plugins": [
//!     {
//!       "name": "conformance",
//!       "version": "0.4.2",
//!       "api_version": "0.1.0",
//!       "kinds": ["adapter"],
//!       "digest": "sha256:<64 hex>",
//!       "source": "https://plugins.example/conformance-0.4.2.wasm"
//!     }
//!   ]
//! }
//! ```
//!
//! Parsing is fail-closed: a wrong schema tag, an empty plugin list, a
//! duplicate name, an invalid entry or a digest that is not
//! `sha256:<64 lowercase hex>` refuses the whole document. The index is
//! what pins a plugin's bytes: [`PluginIndex::verify`] checks a loaded
//! component's sha256 against its entry before the host trusts it.

use std::collections::BTreeSet;
use std::fmt::Write as _;

use serde::Deserialize;
use serde::Serialize;
use sha2::Digest as _;
use sha2::Sha256;

use crate::API_VERSION;
use crate::CODE_DIGEST;
use crate::CODE_INDEX;
use crate::CODE_NOT_INDEXED;
use crate::Descriptor;
use crate::PluginError;
use crate::PluginKind;

/// The schema tag this parser reads.
pub const INDEX_SCHEMA: &str = "halyard-plugins/v1";

/// The digest prefix the index pins (`sha256:<hex>`).
pub const DIGEST_PREFIX: &str = "sha256:";

/// A parsed plugin index document.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PluginIndex {
    /// The document's schema tag (must be `halyard-plugins/v1`).
    pub schema: String,
    /// The indexed plugins, in document order.
    pub plugins: Vec<PluginEntry>,
}

/// One plugin the index offers.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PluginEntry {
    /// The plugin's name (unique in one index).
    pub name: String,
    /// The plugin's own version (semver).
    pub version: String,
    /// The `halyard:plugin` package version the plugin speaks.
    pub api_version: String,
    /// The extension points the plugin serves (non-empty).
    pub kinds: Vec<PluginKind>,
    /// The component's sha256, pinned as `sha256:<64 lowercase hex>`.
    pub digest: String,
    /// Where the component can be fetched from, when the registry says.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
}

/// The lowercase hex sha256 of a component's bytes.
pub fn sha256_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    let mut hex = String::with_capacity(64);
    for byte in digest {
        let _ = write!(hex, "{byte:02x}");
    }
    hex
}

impl PluginIndex {
    /// Parses an index document, fail-closed.
    pub fn parse(text: &str) -> Result<Self, PluginError> {
        let index: Self = serde_json::from_str(text).map_err(|e| {
            PluginError::new(CODE_INDEX, format!("not a {INDEX_SCHEMA} document: {e}"))
        })?;
        index.validate()?;
        Ok(index)
    }

    /// The entry a plugin name resolves to — `E-PLUGIN-NOT-INDEXED` when
    /// the name is absent.
    pub fn entry(&self, name: &str) -> Result<&PluginEntry, PluginError> {
        self.plugins
            .iter()
            .find(|entry| entry.name == name)
            .ok_or_else(|| {
                PluginError::new(
                    CODE_NOT_INDEXED,
                    format!("the index lists no plugin named {name:?}"),
                )
            })
    }

    /// Verifies a loaded component against the index: its declared name
    /// must have an entry, that entry must agree with the declared
    /// descriptor (version, api version, kinds — `E-PLUGIN-INDEX`
    /// otherwise), and the component's sha256 must equal the pinned
    /// digest (`E-PLUGIN-DIGEST` otherwise).
    pub fn verify<'a>(
        &'a self,
        descriptor: &Descriptor,
        bytes: &[u8],
    ) -> Result<&'a PluginEntry, PluginError> {
        let entry = self.entry(&descriptor.name)?;
        if entry.version != descriptor.version
            || entry.api_version != descriptor.api_version
            || entry.kinds != descriptor.kinds
        {
            return Err(PluginError::new(
                CODE_INDEX,
                format!(
                    "the index entry for {:?} declares version {} / api {} / kinds {:?}, the \
                     plugin declares version {} / api {} / kinds {:?}",
                    entry.name,
                    entry.version,
                    entry.api_version,
                    kinds_text(&entry.kinds),
                    descriptor.version,
                    descriptor.api_version,
                    kinds_text(&descriptor.kinds),
                ),
            ));
        }
        let actual = format!("{DIGEST_PREFIX}{}", sha256_hex(bytes));
        if actual != entry.digest {
            return Err(PluginError::new(
                CODE_DIGEST,
                format!(
                    "the component's digest is {actual}, the index pins {} for {:?}",
                    entry.digest, entry.name
                ),
            ));
        }
        Ok(entry)
    }

    fn validate(&self) -> Result<(), PluginError> {
        if self.schema != INDEX_SCHEMA {
            return Err(PluginError::new(
                CODE_INDEX,
                format!(
                    "the index declares schema {:?}, this host reads {INDEX_SCHEMA}",
                    self.schema
                ),
            ));
        }
        if self.plugins.is_empty() {
            return Err(PluginError::new(
                CODE_INDEX,
                "the index lists no plugin (an empty index pins nothing)",
            ));
        }
        let mut seen: BTreeSet<&str> = BTreeSet::new();
        for entry in &self.plugins {
            entry.validate()?;
            if !seen.insert(entry.name.as_str()) {
                return Err(PluginError::new(
                    CODE_INDEX,
                    format!("the index lists {:?} twice", entry.name),
                ));
            }
        }
        Ok(())
    }
}

impl PluginEntry {
    fn validate(&self) -> Result<(), PluginError> {
        let name = self.name.as_str();
        if name.is_empty() || name.trim() != name || name.chars().any(char::is_control) {
            return Err(PluginError::new(
                CODE_INDEX,
                format!("the index entry declares an invalid name {name:?}"),
            ));
        }
        if semver::Version::parse(&self.version).is_err() {
            return Err(PluginError::new(
                CODE_INDEX,
                format!(
                    "the index entry {name:?} declares version {:?}, which is not semver",
                    self.version
                ),
            ));
        }
        if self.api_version != API_VERSION {
            return Err(PluginError::new(
                CODE_INDEX,
                format!(
                    "the index entry {name:?} speaks halyard:plugin {}, this host speaks {API_VERSION}",
                    self.api_version
                ),
            ));
        }
        if self.kinds.is_empty() {
            return Err(PluginError::new(
                CODE_INDEX,
                format!("the index entry {name:?} declares no kind"),
            ));
        }
        let hex = self
            .digest
            .strip_prefix(DIGEST_PREFIX)
            .ok_or_else(|| bad_digest(name, &self.digest))?;
        if hex.len() != 64
            || !hex
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        {
            return Err(bad_digest(name, &self.digest));
        }
        Ok(())
    }
}

fn bad_digest(name: &str, digest: &str) -> PluginError {
    PluginError::new(
        CODE_INDEX,
        format!(
            "the index entry {name:?} pins digest {digest:?}, which is not sha256:<64 lowercase hex>"
        ),
    )
}

fn kinds_text(kinds: &[PluginKind]) -> String {
    let names: Vec<&str> = kinds.iter().map(|kind| kind.as_str()).collect();
    names.join(",")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn digest_of(text: &str) -> String {
        format!("{DIGEST_PREFIX}{}", sha256_hex(text.as_bytes()))
    }

    fn entry(name: &str) -> PluginEntry {
        PluginEntry {
            name: name.to_owned(),
            version: "0.4.2".to_owned(),
            api_version: API_VERSION.to_owned(),
            kinds: vec![PluginKind::Adapter],
            digest: digest_of("the component bytes"),
            source: None,
        }
    }

    fn index_of(plugins: Vec<PluginEntry>) -> String {
        serde_json::to_string(&PluginIndex {
            schema: INDEX_SCHEMA.to_owned(),
            plugins,
        })
        .expect("serialize")
    }

    #[test]
    fn sha256_hex_matches_the_known_vector() {
        assert_eq!(
            sha256_hex(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }

    #[test]
    fn a_well_formed_index_parses() {
        let text = index_of(vec![entry("conformance")]);
        let index = PluginIndex::parse(&text).expect("index");
        assert_eq!(index.plugins.len(), 1);
        assert_eq!(index.entry("conformance").expect("entry").version, "0.4.2");
        assert_eq!(
            index.entry("other").expect_err("absent").code(),
            CODE_NOT_INDEXED
        );
    }

    #[test]
    fn a_wrong_schema_tag_is_refused() {
        let text = index_of(vec![entry("conformance")]).replace(INDEX_SCHEMA, "halyard-plugins/v2");
        assert_eq!(
            PluginIndex::parse(&text).expect_err("schema").code(),
            CODE_INDEX
        );
    }

    #[test]
    fn an_empty_index_is_refused() {
        let text = index_of(vec![]);
        assert_eq!(
            PluginIndex::parse(&text).expect_err("empty").code(),
            CODE_INDEX
        );
    }

    #[test]
    fn a_duplicate_name_is_refused() {
        let text = index_of(vec![entry("conformance"), entry("conformance")]);
        assert_eq!(
            PluginIndex::parse(&text).expect_err("duplicate").code(),
            CODE_INDEX
        );
    }

    #[test]
    fn a_bad_digest_spelling_is_refused() {
        for bad in ["sha256:zz", "sha256:", "md5:abc", "SHA256:abc", "abc"] {
            let mut row = entry("conformance");
            row.digest = bad.to_owned();
            let text = index_of(vec![row]);
            assert_eq!(
                PluginIndex::parse(&text).expect_err(bad).code(),
                CODE_INDEX,
                "{bad}"
            );
        }
        let mut upper = entry("conformance");
        upper.digest = upper.digest.to_uppercase().replace("SHA256:", "sha256:");
        assert_eq!(
            PluginIndex::parse(&index_of(vec![upper]))
                .expect_err("uppercase hex")
                .code(),
            CODE_INDEX
        );
    }

    #[test]
    fn a_foreign_api_version_entry_is_refused() {
        let mut row = entry("conformance");
        row.api_version = "9.9.9".to_owned();
        assert_eq!(
            PluginIndex::parse(&index_of(vec![row]))
                .expect_err("api")
                .code(),
            CODE_INDEX
        );
    }

    #[test]
    fn an_unknown_kind_is_refused() {
        let text = index_of(vec![entry("conformance")]).replace("\"adapter\"", "\"teleporter\"");
        assert_eq!(
            PluginIndex::parse(&text).expect_err("kind").code(),
            CODE_INDEX
        );
    }

    #[test]
    fn verify_accepts_the_pinned_bytes_and_refuses_others() {
        let text = index_of(vec![entry("conformance")]);
        let index = PluginIndex::parse(&text).expect("index");
        let descriptor = Descriptor {
            name: "conformance".to_owned(),
            version: "0.4.2".to_owned(),
            api_version: API_VERSION.to_owned(),
            kinds: vec![PluginKind::Adapter],
        };
        let verified = index
            .verify(&descriptor, b"the component bytes")
            .expect("pinned bytes");
        assert_eq!(verified.name, "conformance");
        let error = index
            .verify(&descriptor, b"tampered component bytes")
            .expect_err("tampered");
        assert_eq!(error.code(), CODE_DIGEST);

        let unlisted = Descriptor {
            name: "stranger".to_owned(),
            ..descriptor
        };
        assert_eq!(
            index
                .verify(&unlisted, b"the component bytes")
                .expect_err("unlisted")
                .code(),
            CODE_NOT_INDEXED
        );
    }

    #[test]
    fn verify_refuses_an_entry_that_disagrees_with_the_descriptor() {
        let text = index_of(vec![entry("conformance")]);
        let index = PluginIndex::parse(&text).expect("index");
        let descriptor = Descriptor {
            name: "conformance".to_owned(),
            version: "0.4.3".to_owned(),
            api_version: API_VERSION.to_owned(),
            kinds: vec![PluginKind::Adapter],
        };
        assert_eq!(
            index
                .verify(&descriptor, b"the component bytes")
                .expect_err("version")
                .code(),
            CODE_INDEX
        );
        let descriptor = Descriptor {
            name: "conformance".to_owned(),
            version: "0.4.2".to_owned(),
            api_version: API_VERSION.to_owned(),
            kinds: vec![PluginKind::Policy],
        };
        assert_eq!(
            index
                .verify(&descriptor, b"the component bytes")
                .expect_err("kinds")
                .code(),
            CODE_INDEX
        );
    }
}
