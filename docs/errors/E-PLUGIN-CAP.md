# E-PLUGIN-CAP

**Code:** `E-PLUGIN-CAP` · **Area:** plugin host (M9 step 1, ADR-0075) ·
**Raised by:** `PluginHost::inspect` / `halyard plugin check`

## What it means

The component imports something the sandbox does not grant.

## Cause

The `halyard:plugin` world declares **no imports**: the host links no
WASI, so there is no ambient filesystem, network or clock. A component
that imports anything — a WASI interface such as
`wasi:filesystem/types@0.2.0`, or another interface — is refused before
instantiation, and the refusal names every import it asked for.

## Fix

Remove the import from the plugin. A capability the plugin genuinely
needs becomes a new import in the WIT world plus a host grant (none
exist at api 0.1.0).

## Command

```bash
halyard plugin check path/to/plugin.wasm
```
