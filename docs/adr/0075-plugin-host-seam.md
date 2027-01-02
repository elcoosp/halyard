# ADR-0075: Plugin host seam — a WASM component-model host over the `halyard:plugin` world (M9 step 1)

- **Status:** accepted
- **Date:** 2027-01-02
- **Milestone:** M9 "Plugin system" — step 1 of the row (the host seam;
  the registry index and the adapter/changelog/policy mirrors follow)
- **Deciders:** autonomous implementation agent (per §0 rule 3)

## Context

The M9 row (T+25→T+28) reads: "WASM component model host (`wasmtime`),
WIT API mirroring `EcosystemAdapter` + `ChangelogRenderer` + `Policy`;
capability-based sandbox (no ambient FS/network); plugin registry index",
with the acceptance row "third-party plugin written in Rust & JS passes
conformance".

The row names one crate that the §7.1 layout reserved from the start —
`halyard-plugin-host`, "the one remaining planned-but-unbuilt slot" —
and a dependency the tree does not carry yet (`wasmtime`). The three
mirrors (`EcosystemAdapter`, `ChangelogRenderer`, `Policy`) are traits
whose full signatures ride on core types (`DiscoverCtx`, `RawPackage`,
`PlanPatch`, `Plan`, the policy inputs) that do not cross a WIT boundary
as-is: a WIT contract is a versioned, language-neutral ABI, so each
mirror is its own slice with its own conformance guest.

What can be decided and built first, offline and deterministically, is
the seam itself: the WIT package, the host that loads a component,
the sandbox that refuses ambient capabilities, the budgets that stop a
plugin from spinning or growing without bound, and a conformance guest
that proves a component satisfying the world is accepted.

## Decision

- **A new workspace crate `halyard-plugin-host`** (the 32nd member),
  depending on `halyard-core`-nothing today and on `wasmtime` with
  default features off: `component-model`, `cranelift`, `runtime`,
  `std`, `wat` — no WASI, no cache, no async, no profiler. The layer
  rule in `xtask/src/layers.rs` carries that external set.
- **The WIT package `halyard:plugin@0.1.0`** (`crates/halyard-plugin-host/
  wit/plugin.wit`): one interface `metadata` (enum `plugin-kind` =
  `adapter | changelog-renderer | policy`; functions `name`,
  `version`, `api-version` → `string` and `kinds` → `list<plugin-kind>`)
  and the world `plugin` that exports it and **declares no imports**.
  The empty import list IS the capability model: the host links no WASI
  and grants nothing, so any import a component asks for is refused
  before instantiation (`E-PLUGIN-CAP`).
- **The host** (`PluginHost::inspect` / `inspect_file`): compile the
  component (`E-PLUGIN-LOAD`), refuse any declared import
  (`E-PLUGIN-CAP`, the refusal names the imports), instantiate against
  a store whose resource limiter caps the shape of every guest: one
  linear memory of at most 16 MiB, one table of at most 10 000
  elements, one instance, with `consume_fuel(true)` and a 100 M-
  instruction fuel budget (`E-PLUGIN-FUEL` when an out-of-fuel trap
  fires — inside a metadata call or in a start function at
  instantiation; any other allocation refusal is
  `E-PLUGIN-CONTRACT`), then read the four metadata calls and
  validate the descriptor (fail-closed):
  - a blank, padded or control-character name, a version that is not
    semver, or an empty kind list is `E-PLUGIN-CONTRACT`;
  - a declared `api-version` other than `0.1.0` is `E-PLUGIN-API`.
  A call that traps for another reason, or a component that does not
  export the interface, is `E-PLUGIN-CONTRACT`; an unreadable path is
  `E-PLUGIN-READ`. The public `PluginKind`/`Descriptor` are serde-
  serializable so the CLI prints the same document under `--format json`
  as it does in human form.
- **The CLI surface**: `halyard plugin check <PATH>` loads one
  component (binary `.wasm` or text `.wat`), prints the descriptor
  (`plugin <name> <version> (halyard:plugin <api>)` + the kinds line, or
  the JSON document), and exits non-zero with the `E-PLUGIN-*` code on
  any refusal. It touches no network and no workspace state.
- **The conformance guest** (`tests/fixtures/conformance.wat`): the
  smallest component that satisfies the world — static strings in linear
  memory, canonical-ABI return areas, one kind (`adapter`), no imports.
  It is text, not a committed binary: the host compiles WAT directly.
  Three more fixtures carry the adversarial sides: a component importing
  `wasi:filesystem/types@0.2.0` (capability refusal), one whose `name`
  loops forever (fuel budget), and the invalid-descriptor cases derived
  from the conformance guest by byte-preserving string edits in the
  test.
- **Not implemented** (recorded-open, the remaining M9 slices): the
  registry index document, the WIT mirrors of `EcosystemAdapter`
  (`discover`/`edit_versions`/`patch_lockfile`), the `ChangelogRenderer`
  and `Policy` interfaces, a JS/TS guest toolchain (`jco`), plugin
  discovery from config, and epoch-based interruption
  (`set_epoch_deadline`) — fuel metering already bounds a spinning
  plugin deterministically, but the budget is instruction count, not
  wall-clock time: a loop that calls host helpers burns fuel far slower
  than a bare spin, so a hostile guest can still cost tens of seconds
  before the budget fires. Epoch interruption is the follow-up that
  bounds wall-clock time.

## Consequences

- The workspace gains its heaviest dependency (`wasmtime`), compiled
  into `halyard-cli`. The release binary's size budget (§14.1, 8 MB) is
  now a live question for the packaging work — recorded, not measured
  here (the local gate is vacuous without a release build).
- Every plugin refusal is one of six documented codes
  (`E-PLUGIN-READ`, `E-PLUGIN-LOAD`, `E-PLUGIN-CAP`, `E-PLUGIN-CONTRACT`,
  `E-PLUGIN-FUEL`, `E-PLUGIN-API`), each with a `docs/errors/` page.
- The world's api version is a hard gate at `0.1.0`: an incompatible
  WIT change bumps it and the host refuses older guests instead of
  mis-linking them.
- The next slice widens the WIT: the `policy` interface is the smallest
  mirror (pure value in, verdict out), so it is the natural step 2.
