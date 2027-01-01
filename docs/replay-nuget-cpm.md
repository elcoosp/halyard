# NuGet CPM corpus replay (real public repositories)

Run on 2026-12-31 against two small public .NET repositories that manage
package versions centrally. The replay exercises the parser, CPM
resolution, the workspace graph and the planner on real-world
manifests — not fixtures.

| Repository | Pinned commit | Packages discovered | CPM file | Version carrier |
|---|---|---|---|---|
| `mattjohnsonpint/GeoTimeZone` | `4d6c52d7bc9e4e3bcf3ee1cb698ce1de372981c3` | 4 (`GeoTimeZone` at 7.0.0, three without a project version) | root `Directory.Packages.props` (5 rows) | project `<Version>` on the library only |
| `KirovAir/TwilightBoxart` | `c7b17672c11cde7f283268ec1176460ff2360c79` | 6 NuGet + 1 Dockerfile row | root `Directory.Packages.props` (commented rows) | `Directory.Build.props` `<Version>2.4.0</Version>` |

Two extra repositories were run for triage only: `microsoft/slngen`
(`e5e24d5ae6d8ead6425747b5e7cd422e6a7c53ac`, CPM rows with MSBuild
property-expression versions, Nerdbank.GitVersioning `version.json`)
and `helios-io/DedicatedThreadPool` (`83ee1eccd870ee6e7c7b9560a961649a33873788`).

## Commands

```sh
git clone --depth 1 https://github.com/<owner>/<repo>.git
git fetch --unshallow
halyard doctor -C <repo>          # discovery warnings
halyard status -C <repo>          # package rows and versions
halyard graph  -C <repo>          # internal edges
halyard plan -C <repo> --format json
```

The replay is network-bound (clone) and read-only; nothing is written
into the cloned checkouts.

## What broke on the real manifests

1. **`Directory.Build.props` version inheritance (fixed).** On
   TwilightBoxart every project takes its pack version from
   `Directory.Build.props` (`<Version>2.4.0</Version>`), so before the
   fix all six projects planned as `no-version` (`status` showed `-`).
   The nuget adapter now reads the nearest `Directory.Build.props` and
   inherits its literal `<PackageVersion>`/`<Version>` when the project
   declares none; the props file carries the edit site, the apply shell
   routes it to the nuget patch, and non-semver inherited spellings are
   warned. After the fix all six rows discover at `2.4.0`.
   Caveat: the shared props version is one edit site. Per-package
   divergent bumps on the same site refuse the plan with
   `E-PLAN-CONFLICT` (identical targets dedupe); the plan never lets a
   last write win.
2. **MSBuild property-expression central rows (resolved when the
   property is literal in the same file; warned otherwise).** slngen's
   `Directory.Packages.props` carries
   `<PackageVersion Include="Microsoft.Build" Version="$(MicrosoftBuildPackageVersion)" />`
   with `<MicrosoftBuildPackageVersion>17.14.28</MicrosoftBuildPackageVersion>`
   in the same file's `<PropertyGroup>`. The row now resolves to
   `17.14.28` and the property's value span is the edit site (one edit
   updates every row referencing it). A `$(Prop)` with no literal
   same-file definition (another file, a conditioned group, or a
   chained expression) keeps its raw text and warns
   `unevaluated-property`.
3. **Project versions defined by Nerdbank.GitVersioning (decided).**
   slngen computes its version through `version.json`
   (Nerdbank.GitVersioning). The documented file format names the
   release line in its `version` field (`x.y` or `x.y.z`) and derives
   the next component from the git version height (the commit count
   since that version line changed), so the pack-time version is a
   history computation a manifest planner does not evaluate. The row stays unpublished and is
   now warned `nbgv-version` naming the version file instead of the
   generic `no-version`; an unrelated `version.json` (no NBGV schema
   reference or property) keeps the generic warning. Recorded as a
   non-goal, not silently unmodeled.
4. **`<PackageReference>` inside `<ItemDefinitionGroup>` (correct).**
   slngen's `ItemDefinitionGroup` row carries only metadata
   (`PrivateAssets`); the parser did not turn it into a dependency.
5. **Repeated `ProjectReference` rows (faithful).** slngen's tool
   project references the library three times (one per target
   framework); the graph shows the three edges as the manifest declares
   them.
6. **Dockerfile without an OCI version label (faithful).**
   TwilightBoxart's `TwilightBoxart.Web/Dockerfile` is discovered as a
   docker row with `no-version`; the directory-derived identity
   (`TwilightBoxart.Web`) collides in text with the NuGet project name
   but lives in a different ecosystem and plans separately.

No discovery parse error occurred on any of the five repositories; the
gaps above are modeled-subset boundaries, not mangled parses.
