# E-PLUGIN-DIGEST

**Code:** `E-PLUGIN-DIGEST` · **Area:** plugin host (M9 step 2, ADR-0076) ·
**Raised by:** `PluginIndex::verify` / `halyard plugin check --index`

## What it means

The component's sha256 differs from the digest the index pins for the
plugin it declares itself to be.

## Cause

- the file is not the build the index pinned (rebuilt, edited,
  truncated, or a different artifact with the same declared name);
- the index entry is stale.

## Fix

Fetch the pinned build of the plugin, or update the index entry to the
digest of the build you intend to ship.

## Command

```bash
halyard plugin check plugin.wasm --index index.json
```
