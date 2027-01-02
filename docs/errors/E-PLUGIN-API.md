# E-PLUGIN-API

**Code:** `E-PLUGIN-API` · **Area:** plugin host (M9 step 1, ADR-0075) ·
**Raised by:** `PluginHost::inspect` / `halyard plugin check`

## What it means

The plugin speaks another `halyard:plugin` version than this host.

## Cause

- the plugin's declared `api-version` is not `0.1.0` (the host's
  `API_VERSION`). The WIT package version is a hard gate: a plugin
  built against a different contract is never mis-linked.

## Fix

Rebuild the plugin against the `halyard:plugin@0.1.0` package, or use a
halyard whose host speaks the plugin's version.

## Command

```bash
halyard plugin check path/to/plugin.wasm
```
