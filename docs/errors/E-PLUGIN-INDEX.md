# E-PLUGIN-INDEX

**Code:** `E-PLUGIN-INDEX` · **Area:** plugin host (M9 step 2, ADR-0076) ·
**Raised by:** `PluginIndex::parse` / `PluginIndex::verify` /
`halyard plugin check --index` / `halyard plugin index`

## What it means

The plugin index document is malformed, or its entry for a plugin
disagrees with the descriptor the plugin declares.

## Cause

- the path cannot be read, or the text is not a `halyard-plugins/v1`
  JSON document;
- the document's `schema` tag is not `halyard-plugins/v1`;
- the `plugins` list is empty (an index that pins nothing is refused);
- one plugin name is listed twice;
- an entry has an invalid name (blank, padded or carrying a control
  character), a non-semver `version`, an `api_version` other than the
  host's `0.1.0`, an empty `kinds` list or an unknown kind;
- an entry's `digest` is not `sha256:` followed by 64 lowercase hex
  characters;
- the index entry agrees on the name but not on the version, the api
  version or the kinds the plugin actually declares.

## Fix

Serve a well-formed `halyard-plugins/v1` document (see ADR-0076 for the
shape), and refresh the entry when the plugin's descriptor changes.

## Command

```bash
halyard plugin index index.json
halyard plugin check plugin.wasm --index index.json
```
