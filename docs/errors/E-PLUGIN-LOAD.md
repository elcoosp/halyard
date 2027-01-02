# E-PLUGIN-LOAD

**Code:** `E-PLUGIN-LOAD` · **Area:** plugin host (M9 step 1, ADR-0075) ·
**Raised by:** `PluginHost::inspect` / `halyard plugin check`

## What it means

The bytes are not a loadable WebAssembly component.

## Cause

- the file is not WebAssembly at all, or is a core module rather than a
  component (planners wrap core modules in a component — `wasm-tools
  component new`, or `cargo component build` for a Rust guest);
- a component that fails validation against the component model (a
  result type that does not match its canon lift, an invalid export
  name, …).

## Fix

Build the plugin as a component that exports the
`halyard:plugin/metadata@0.1.0` interface, then re-run
`halyard plugin check`.

## Command

```bash
halyard plugin check path/to/plugin.wasm
```
