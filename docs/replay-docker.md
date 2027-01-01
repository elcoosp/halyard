# Corpus replay — Docker image tags cell (real public repositories)

Run on 2027-01-01 against small public repositories (network-bound
clone, read-only replay).

| Repository | Pinned commit | Rows discovered | Outcome |
|---|---|---|---|
| `cernopendata/cernopendata-client` | full clone | 1 (`cernopendata-client` @ `1.0.2`, title label) | plans 2.0.0 (breaking), one `Dockerfile` label patch |
| `GraphLite-AI/GraphLite` | `100` commits | 1 docker row among 4 cargo rows (`GraphLite` @ `0.0.1`, uppercase title) | plans 0.0.2; the docker row stays unpublishable (uppercase title is outside the Docker repository grammar) |
| `container-registry/container-registry` | full clone | 7 variant rows (`dockerfile.core`, `dockerfile.exporter`, `dockerfile.dev.core`, …) | all skipped `no_version` — the version label is ARG-interpolated (`${harbor_version}`) |

## What broke on the real manifests

1. **Bare label value running to the end of the line
   (`container-registry`) — fixed.** `LABEL
   org.opencontainers.image.version=${harbor_version}` with no trailing
   byte failed the whole Dockerfile parse ("the value end boundary
   falls outside the line"): the span's closing boundary indexed one
   past the flattened line. The end boundary now closes one byte past
   the last value byte; the value is non-canonical (semver parse fails),
   warned `non-canonical-version`, unpublishable, never rewritten.
2. **ARG-interpolated version labels (`container-registry`) — expected
   subset.** All 7 rows skip `no_version`; reading the `ARG` default
   (or a build-arg override) is the recorded-open ARG grammar (D6).
3. **Uppercase OCI title (`GraphLite`) — expected.** The title label is
   the identity (`GraphLite`), which is outside the Docker repository
   grammar; the row plans and tags but stays unpublishable so the probe
   never sends an invalid name.
4. **`x-release-please` marker comments (`cernopendata-client`) —
   consumed unmodeled.** The version label between the markers is the
   site; the marker comments are ordinary comments.
5. **Variants (`container-registry`) — identity.** Seven manifests
   under `dockerfile/` derive `dockerfile.core`, `dockerfile.exporter`,
   `dockerfile.dev.core`, … (directory-qualified by each variant
   discriminator) with no collisions.

No discovery parse error occurred after the bare-value fix; the
remaining gaps are the ARG-interpolated label grammar and stage
reachability (D6).
