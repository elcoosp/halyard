# E-PLUGIN-READ

**Code:** `E-PLUGIN-READ` · **Area:** plugin host (M9 step 1, ADR-0075) ·
**Raised by:** `PluginHost::inspect_file` / `halyard plugin check`

## What it means

The plugin component path could not be read.

## Cause

- the path does not exist, is a directory, or the process lacks the
  permission to read it.

## Fix

Pass the path of a readable plugin component (`.wasm`, or the same
component in text form `.wat`).

## Command

```bash
halyard plugin check path/to/plugin.wasm
```
