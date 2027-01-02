# E-PLUGIN-CONTRACT

**Code:** `E-PLUGIN-CONTRACT` · **Area:** plugin host (M9 step 1, ADR-0075) ·
**Raised by:** `PluginHost::inspect` / `halyard plugin check`

## What it means

The component does not satisfy the `halyard:plugin` world, a call into
it trapped, or the descriptor it declared is invalid.

## Cause

- the component does not export the `halyard:plugin/metadata@0.1.0`
  interface (instantiation fails on the missing export);
- a metadata call trapped (an `unreachable`, an out-of-bounds access, a
  memory growth the 16 MiB ceiling refused) — everything but the fuel
  budget, which is `E-PLUGIN-FUEL`;
- the guest's own allocation is past the sandbox ceiling at
  instantiation: a linear memory larger than 16 MiB, a second memory,
  a table past 10 000 elements, a second table or instance;
- the declared name is blank, padded with whitespace or carries a
  control character;
- the declared version is not semver;
- the declared kind list is empty.

## Fix

Export the world's `metadata` interface with a non-empty name, a semver
version and at least one kind (`adapter`, `changelog-renderer`,
`policy`).

## Command

```bash
halyard plugin check path/to/plugin.wasm
```
