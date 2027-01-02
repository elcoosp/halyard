# E-PLUGIN-NOT-INDEXED

**Code:** `E-PLUGIN-NOT-INDEXED` · **Area:** plugin host (M9 step 2, ADR-0076) ·
**Raised by:** `PluginIndex::verify` / `halyard plugin check --index`

## What it means

The name the plugin declares has no entry in the index.

## Cause

- the index lists other plugins (or an older name) — the plugin is not
  a pinned one.

## Fix

Add an entry for the plugin to the index (its version, api version,
kinds and the sha256 of its component), or check a plugin the index
does list.

## Command

```bash
halyard plugin index index.json
halyard plugin check plugin.wasm --index index.json
```
