# ADR-0076: Plugin registry index — a pinned `halyard-plugins/v1` document and sha256 verification (M9 step 2)

- **Status:** accepted
- **Date:** 2027-01-02
- **Milestone:** M9 "Plugin system" — step 2 of the row (the registry
  index; the WIT mirrors and the JS guest toolchain follow)
- **Deciders:** autonomous implementation agent (per §0 rule 3)

## Context

ADR-0075 shipped the host seam: a component is compiled, its imports
refused, instantiated under a fuel budget and its descriptor validated.
Nothing yet says *which* plugins a registry offers, *which version* of
each is current, or *which bytes* a given name is pinned to — the row's
third clause, "plugin registry index", is about exactly that.

The pipeline rule is the one every data source in halyard follows (I5):
the network source enters as a value behind a seam, and the document
that comes back is parsed, validated and checked offline.

## Decision

- **The index document** (`halyard-plugins/v1`), a JSON file a
  registry serves:

  ```json
  {
    "schema": "halyard-plugins/v1",
    "plugins": [
      {
        "name": "conformance",
        "version": "0.4.2",
        "api_version": "0.1.0",
        "kinds": ["adapter"],
        "digest": "sha256:<64 lowercase hex>",
        "source": "https://plugins.example/conformance-0.4.2.wasm"
      }
    ]
  }
  ```

  `source` is optional (a registry may only publish digests). A plugin
  name is unique in one index; its version is semver; `kinds` is the
  same `plugin-kind` enum the WIT world uses (`adapter`,
  `changelog-renderer`, `policy` — an unknown kind refuses the
  document); `api_version` must be the host's `0.1.0`; `digest` must be
  `sha256:` plus exactly 64 lowercase hex characters.
- **Parsing is fail-closed** (`halyard_plugin_host::index`): a wrong
  schema tag, an **empty plugin list** (an index that pins nothing is
  refused, the same zero-work rule as the M12 gates), a duplicate name,
  an invalid entry or a malformed digest refuses the whole document
  with `E-PLUGIN-INDEX`.
- **Verification** (`PluginIndex::verify`): a loaded component is
  checked against the index in three steps — its declared name must
  have an entry (`E-PLUGIN-NOT-INDEXED`), that entry must agree with
  the descriptor the plugin declares (version, api version, kinds —
  `E-PLUGIN-INDEX` otherwise, so a stale index is caught rather than a
  silently substituted plugin), and the component's sha256 must equal
  the pinned digest (`E-PLUGIN-DIGEST` otherwise). The digest is the
  conventional `sha256` hex (`sha2`); the host reads the bytes it
  compiled, never a re-fetch.
- **The CLI surface**: `halyard plugin check <PATH> --index <INDEX>`
  inspects the component as in ADR-0075 and then verifies it against
  the index (the human output gains an `index: pinned at sha256:…`
  line; `--format json` stays exactly the descriptor document).
  `halyard plugin index <PATH>` prints the parsed document — one
  `name version [kinds] digest` line per entry, or the JSON document
  under `--format json`. An unreadable index path is `E-PLUGIN-INDEX`.
- **Not implemented** (recorded-open): fetching the index or the plugin
  bytes over HTTP (the transport seam a registry client would sit on),
  signature verification beyond the digest (a registry is trusted for
  its digest), and a lockfile that pins an index entry.

## Consequences

- A plugin is only trusted when the bytes match the digest the index
  pins; the descriptor must agree with the index entry, so a registry
  cannot silently swap a `policy` plugin for an `adapter` one.
- Three more documented codes: `E-PLUGIN-INDEX`, `E-PLUGIN-DIGEST`,
  `E-PLUGIN-NOT-INDEXED` (nine `E-PLUGIN-*` codes in total).
- The index is pure data: every parse and verify case is an offline
  test with literal JSON strings, and the CLI tests drive the whole
  `check --index` path through a real component fixture.
