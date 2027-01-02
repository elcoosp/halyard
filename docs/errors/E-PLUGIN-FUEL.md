# E-PLUGIN-FUEL

**Code:** `E-PLUGIN-FUEL` · **Area:** plugin host (M9 step 1, ADR-0075) ·
**Raised by:** `PluginHost::inspect` / `halyard plugin check`

## What it means

The plugin exhausted the host's deterministic budget.

## Cause

- the plugin burned its fuel budget (100 M instructions by default) —
  a loop that never returns is stopped here instead of hanging the
  host, in a start function at instantiation as much as inside a
  metadata call;
- the host could not install the fuel budget on its store (the engine
  was not configured to consume fuel).

## Fix

Make the plugin return: a metadata call reads static values and does
no work. There is no flag to raise the budget at api 0.1.0.

## Command

```bash
halyard plugin check path/to/plugin.wasm
```
