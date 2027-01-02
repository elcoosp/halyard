//! The M9 plugin host seam (ADR-0075): a WASM component-model host over
//! the `halyard:plugin` world.
//!
//! A plugin is a component (`halyard-plugin.wasm` or the same component in
//! text form) that exports the `halyard:plugin/metadata@0.1.0` interface
//! and imports nothing. The host:
//!
//! 1. compiles the component ([`PluginHost::inspect`]),
//! 2. refuses any component that declares an import — the sandbox grants
//!    no ambient filesystem, network or clock (`E-PLUGIN-CAP`),
//! 3. instantiates it against a store with a fuel budget and a memory
//!    ceiling — one memory, one table, one instance, 16 MiB of memory
//!    and 10 000 table elements at most (`E-PLUGIN-FUEL` when the fuel
//!    runs out, `E-PLUGIN-CONTRACT` when a limit refuses the guest's
//!    own allocation),
//! 4. reads the descriptor the plugin declares and validates it
//!    (`E-PLUGIN-CONTRACT`, `E-PLUGIN-API`).
//!
//! The WIT contract lives in `wit/plugin.wit`; `wasmtime`'s own
//! `bindgen!` turns it into the typed host surface below.

use std::fmt;
use std::path::Path;

use wasmtime::Config;
use wasmtime::Engine;
use wasmtime::Store;
use wasmtime::StoreLimits;
use wasmtime::StoreLimitsBuilder;

pub mod index;

mod wit {
    wasmtime::component::bindgen!({
        path: "wit",
        world: "plugin",
    });
}

use wit::Plugin;
use wit::exports;

/// The `halyard:plugin` package version this host speaks.
pub const API_VERSION: &str = "0.1.0";

/// Default fuel budget for one inspection: a deterministic instruction
/// budget, so a plugin cannot spin for wall-clock time.
pub const DEFAULT_FUEL: u64 = 100_000_000;

/// Default memory ceiling of the sandbox, in bytes (16 MiB) — per
/// memory, with the store capped at one memory.
pub const DEFAULT_MEMORY_BYTES: usize = 16 * 1024 * 1024;

/// Default table-element ceiling (per table; the store is capped at one
/// table).
pub const DEFAULT_TABLE_ELEMENTS: usize = 10_000;

/// `E-PLUGIN-READ`: the plugin path could not be read.
pub const CODE_READ: &str = "E-PLUGIN-READ";
/// `E-PLUGIN-LOAD`: the bytes are not a loadable component.
pub const CODE_LOAD: &str = "E-PLUGIN-LOAD";
/// `E-PLUGIN-CAP`: the component imports something the sandbox does not
/// grant.
pub const CODE_CAP: &str = "E-PLUGIN-CAP";
/// `E-PLUGIN-CONTRACT`: the component does not export the world's
/// interface, a call trapped, or the descriptor it declared is invalid.
pub const CODE_CONTRACT: &str = "E-PLUGIN-CONTRACT";
/// `E-PLUGIN-FUEL`: the plugin burned its fuel budget.
pub const CODE_FUEL: &str = "E-PLUGIN-FUEL";
/// `E-PLUGIN-API`: the plugin declares a `halyard:plugin` version this
/// host does not speak.
pub const CODE_API: &str = "E-PLUGIN-API";
/// `E-PLUGIN-INDEX`: the plugin index document is malformed, or its
/// entry disagrees with the descriptor the plugin declares.
pub const CODE_INDEX: &str = "E-PLUGIN-INDEX";
/// `E-PLUGIN-DIGEST`: the component's sha256 differs from the digest the
/// index pins.
pub const CODE_DIGEST: &str = "E-PLUGIN-DIGEST";
/// `E-PLUGIN-NOT-INDEXED`: the plugin's declared name has no entry in
/// the index.
pub const CODE_NOT_INDEXED: &str = "E-PLUGIN-NOT-INDEXED";

/// The extension points a plugin can serve (the WIT `plugin-kind` enum).
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Deserialize, serde::Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum PluginKind {
    /// An ecosystem adapter (`EcosystemAdapter` mirror).
    Adapter,
    /// A changelog renderer (`ChangelogRenderer` mirror).
    ChangelogRenderer,
    /// A policy (`Policy` mirror).
    Policy,
}

impl PluginKind {
    /// The kebab-case name the descriptor prints.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Adapter => "adapter",
            Self::ChangelogRenderer => "changelog-renderer",
            Self::Policy => "policy",
        }
    }

    fn from_wit(kind: exports::halyard::plugin::metadata::PluginKind) -> Self {
        use exports::halyard::plugin::metadata::PluginKind as Wit;
        match kind {
            Wit::Adapter => Self::Adapter,
            Wit::ChangelogRenderer => Self::ChangelogRenderer,
            Wit::Policy => Self::Policy,
        }
    }
}

/// The descriptor a plugin declares about itself (the validated form of
/// the WIT `metadata` interface).
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct Descriptor {
    /// The plugin's declared name (non-empty).
    pub name: String,
    /// The plugin's own version (semver).
    pub version: String,
    /// The `halyard:plugin` version the plugin speaks.
    pub api_version: String,
    /// The extension points the plugin serves (non-empty).
    pub kinds: Vec<PluginKind>,
}

/// A plugin refusal: a stable `E-PLUGIN-*` code plus the human message.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PluginError {
    code: &'static str,
    message: String,
}

impl PluginError {
    pub(crate) fn new(code: &'static str, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
        }
    }

    /// The stable error code (`E-PLUGIN-*`).
    pub fn code(&self) -> &'static str {
        self.code
    }

    /// The human message.
    pub fn message(&self) -> &str {
        &self.message
    }
}

impl fmt::Display for PluginError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.code, self.message)
    }
}

impl std::error::Error for PluginError {}

/// The component-model host: one engine (fuel metering on, component
/// model on) plus the budgets every inspection runs under.
#[derive(Clone)]
pub struct PluginHost {
    engine: Engine,
    fuel: u64,
    memory_bytes: usize,
}

impl PluginHost {
    /// A host with the default fuel budget and memory ceiling.
    pub fn new() -> Result<Self, PluginError> {
        let mut config = Config::new();
        config.consume_fuel(true);
        let engine = Engine::new(&config)
            .map_err(|e| PluginError::new(CODE_LOAD, format!("engine: {e}")))?;
        Ok(Self {
            engine,
            fuel: DEFAULT_FUEL,
            memory_bytes: DEFAULT_MEMORY_BYTES,
        })
    }

    /// A host with an explicit fuel budget and memory ceiling (the
    /// conformance tests drive the limits through this).
    pub fn with_budgets(fuel: u64, memory_bytes: usize) -> Result<Self, PluginError> {
        let mut host = Self::new()?;
        host.fuel = fuel;
        host.memory_bytes = memory_bytes;
        Ok(host)
    }

    /// Inspect a plugin from its bytes: load it, enforce the sandbox,
    /// read and validate the descriptor.
    pub fn inspect(&self, bytes: &[u8]) -> Result<Descriptor, PluginError> {
        let component = wasmtime::component::Component::new(&self.engine, bytes)
            .map_err(|e| PluginError::new(CODE_LOAD, format!("not a loadable component: {e:#}")))?;
        self.refuse_imports(&component)?;
        let mut store = self.store();
        store
            .set_fuel(self.fuel)
            .map_err(|e| PluginError::new(CODE_FUEL, format!("fuel: {e}")))?;
        let linker = wasmtime::component::Linker::<StoreLimits>::new(&self.engine);
        let bindings = Plugin::instantiate(&mut store, &component, &linker)
            .map_err(|e| classify("instantiate", &e))?;
        let metadata = bindings.halyard_plugin_metadata();
        let name = call(&mut store, |store| metadata.call_name(store))?;
        let version = call(&mut store, |store| metadata.call_version(store))?;
        let api_version = call(&mut store, |store| metadata.call_api_version(store))?;
        let kinds = call(&mut store, |store| metadata.call_kinds(store))?;
        validate(Descriptor {
            name,
            version,
            api_version,
            kinds: kinds.into_iter().map(PluginKind::from_wit).collect(),
        })
    }

    /// Inspect a plugin from a file path. The path may be a binary
    /// component (`.wasm`) or the same component in text form (`.wat`).
    pub fn inspect_file(&self, path: &Path) -> Result<Descriptor, PluginError> {
        let bytes = std::fs::read(path)
            .map_err(|e| PluginError::new(CODE_READ, format!("{}: {e}", path.display())))?;
        self.inspect(&bytes)
    }

    fn store(&self) -> Store<StoreLimits> {
        let limits = StoreLimitsBuilder::new()
            .memory_size(self.memory_bytes)
            .table_elements(DEFAULT_TABLE_ELEMENTS)
            .memories(1)
            .instances(1)
            .tables(1)
            .build();
        let mut store = Store::new(&self.engine, limits);
        store.limiter(|limits: &mut StoreLimits| limits);
        store
    }

    /// The sandbox: the world declares no imports, so ANY import the
    /// component asks for is a capability the host does not grant.
    fn refuse_imports(
        &self,
        component: &wasmtime::component::Component,
    ) -> Result<(), PluginError> {
        let asked: Vec<String> = component
            .component_type()
            .imports(&self.engine)
            .map(|(name, _)| name.to_owned())
            .collect();
        if asked.is_empty() {
            Ok(())
        } else {
            Err(PluginError::new(
                CODE_CAP,
                format!(
                    "the sandbox grants no imports (no filesystem, no network, no clock); \
                     the component imports: {}",
                    asked.join(", ")
                ),
            ))
        }
    }
}

/// Runs one plugin call, mapping a trap to its own code (see
/// [`classify`]).
fn call<T>(
    store: &mut Store<StoreLimits>,
    invoke: impl FnOnce(&mut Store<StoreLimits>) -> wasmtime::Result<T>,
) -> Result<T, PluginError> {
    invoke(store).map_err(|e| classify("the plugin call failed", &e))
}

/// Classifies a host-side error: an out-of-fuel trap is `E-PLUGIN-FUEL`
/// (at instantiation — a start function that spins — as much as inside a
/// metadata call), everything else is `E-PLUGIN-CONTRACT`.
fn classify(context: &str, e: &wasmtime::Error) -> PluginError {
    let out_of_fuel = matches!(
        e.downcast_ref::<wasmtime::Trap>(),
        Some(wasmtime::Trap::OutOfFuel)
    );
    if out_of_fuel {
        PluginError::new(
            CODE_FUEL,
            format!("the plugin exhausted its fuel budget: {e:#}"),
        )
    } else {
        PluginError::new(CODE_CONTRACT, format!("{context}: {e:#}"))
    }
}

/// Validates the declared descriptor (fail-closed): a blank name, a
/// version that is not semver, a foreign api version or an empty kind
/// list is refused.
fn validate(descriptor: Descriptor) -> Result<Descriptor, PluginError> {
    let name = descriptor.name.as_str();
    if name.is_empty() || name.trim() != name || name.chars().any(char::is_control) {
        return Err(PluginError::new(
            CODE_CONTRACT,
            "the plugin declares a blank, padded or control-character name",
        ));
    }
    if semver::Version::parse(&descriptor.version).is_err() {
        return Err(PluginError::new(
            CODE_CONTRACT,
            format!(
                "the plugin declares version {:?}, which is not semver",
                descriptor.version
            ),
        ));
    }
    if descriptor.api_version != API_VERSION {
        return Err(PluginError::new(
            CODE_API,
            format!(
                "the plugin speaks halyard:plugin {}, this host speaks {API_VERSION}",
                descriptor.api_version
            ),
        ));
    }
    if descriptor.kinds.is_empty() {
        return Err(PluginError::new(
            CODE_CONTRACT,
            "the plugin declares no kind (adapter, changelog-renderer, policy)",
        ));
    }
    Ok(descriptor)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kind_names_are_the_wit_names() {
        assert_eq!(PluginKind::Adapter.as_str(), "adapter");
        assert_eq!(PluginKind::ChangelogRenderer.as_str(), "changelog-renderer");
        assert_eq!(PluginKind::Policy.as_str(), "policy");
    }

    #[test]
    fn validate_refuses_each_bad_field() {
        let good = Descriptor {
            name: "conformance".to_owned(),
            version: "0.1.0".to_owned(),
            api_version: API_VERSION.to_owned(),
            kinds: vec![PluginKind::Adapter],
        };
        assert_eq!(validate(good.clone()).expect("good"), good);

        let mut blank = good.clone();
        blank.name = "  ".to_owned();
        assert_eq!(validate(blank).expect_err("blank").code(), CODE_CONTRACT);

        let mut bad_version = good.clone();
        bad_version.version = "one".to_owned();
        assert_eq!(
            validate(bad_version).expect_err("version").code(),
            CODE_CONTRACT
        );

        let mut foreign_api = good.clone();
        foreign_api.api_version = "9.9.9".to_owned();
        assert_eq!(validate(foreign_api).expect_err("api").code(), CODE_API);

        let mut no_kinds = good;
        no_kinds.kinds.clear();
        assert_eq!(validate(no_kinds).expect_err("kinds").code(), CODE_CONTRACT);
    }
}
