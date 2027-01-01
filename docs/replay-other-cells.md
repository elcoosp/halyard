# Corpus replay — Maven/Gradle, RubyGems cells (real public repositories)

Run on 2026-12-31/2027-01-01 against small public repositories for the
remaining M8 cells (network-bound clone, read-only replay).

| Repository | Pinned commit | Cell | Rows discovered | Outcome |
|---|---|---|---|---|
| `brettwooldridge/HikariCP` | `2985` commits, 103 tags | Maven | 1 (`HikariCP` @ `7.1.1-SNAPSHOT`) | plans 7.2.0 (feat) / 7.1.1 (fix, snapshot release) |
| `google/gson` | `2296` commits, 28 tags | Maven (multi-module) | 8 rows, all inherited `2.15.1-SNAPSHOT` | plans 2.16.0 (all `pom.xml` modules lockstep at the strongest bump; `gson-extras` keeps its own `extras/pom.xml` site at 2.15.1) |
| `mockk/mockk` | `3281` commits, 107 tags | Gradle (Kotlin, multi-project) | all modules @ `1.14.14-SNAPSHOT` from shared `gradle.properties` | plans 1.15.0 (all modules lockstep, one `gradle.properties` patch) |
| `rack/rack` | `3496` commits, 34 tags | RubyGems | 1 (`rack` @ `3.2.0` via `Rack::VERSION`) | plans 3.2.1 (`lib/rack/version.rb` patch) |
| `sinatra/sinatra` | `4700` commits, 88 tags | RubyGems | 3 gems (`sinatra` @ `4.2.2` via `VERSION`, `sinatra-contrib` via `Sinatra::Contrib::VERSION`, `rack-protection` via `Rack::Protection::VERSION`) | all plan 4.2.3 |

## What broke on the real manifests

1. **RubyGems positional constructor (`sinatra`) — fixed.** Sinatra's
   gemspec uses the documented two-argument constructor
   `Gem::Specification.new 'sinatra', version do |s|` (the name comes
   from a literal argument, the version from a `VERSION` file read into
   a local variable). The scanner rejected the file outright ("no
   Gem::Specification.new do |var| ... end block"). It now accepts the
   positional form: a literal name argument is the identity, a literal
   version argument is captured with its span, and a non-literal version
   argument is warned `non-canonical-version` (unpublishable, never
   rewritten) instead of failing discovery.
2. **Gradle `buildSrc` rows (`mockk`) — fixed.** `buildSrc/build.gradle.kts`
   was discovered as a package row. `buildSrc` is Gradle's build-logic
   directory (documented as outside the subset); the adapter and walk now
   exclude any path with a `buildSrc` component.
3. **Shared version sites release in lockstep (gson, mockk) — fixed.**
   Multi-module Maven builds inherit the root `pom.xml` version and
   multi-project Gradle builds read a shared `gradle.properties`
   `version`. The planner now unions every package whose `version_site`
   is the same file + span, raises all members to the strongest bump
   (`lockstep_group` cascade reason), and releases them together at one
   target — gson plans 2.16.0 across all `pom.xml` modules and mockk
   1.15.0 across all modules from one `gradle.properties` patch. The
   `E-PLAN-CONFLICT` guard stays for rows that still compute different
   targets at one site.
4. **Maven `-SNAPSHOT` current versions (HikariCP, gson, mockk) — fixed.**
   A `-SNAPSHOT` version parses as a semver prerelease, but Maven's
   `SNAPSHOT` is the build qualifier of the upcoming release, not a
   published prerelease. The bump algebra now treats it that way: a fix
   bump from `X.Y.Z-SNAPSHOT` releases the stripped triple
   (`7.1.1-SNAPSHOT` → `7.1.1`), while feature and breaking bumps clear
   the qualifier through the ordinary minor/major algebra
   (`7.1.1-SNAPSHOT` → `7.2.0`, HikariCP).
5. **RubyGems dynamic versions (rack, sinatra) — fixed.** Rack's
   gemspec assigns `Rack::VERSION` from `lib/rack/version.rb`; Sinatra
   reads a `VERSION` file through a local variable, and
   `sinatra-contrib` aliases `Sinatra::Contrib::VERSION`. The adapter now
   resolves a non-literal version expression through the gem's own
   files: a constant path through a `version.rb` under the gem root
   (nested `module` nesting builds the qualified name; the literal's
   span in `version.rb` is the edit site), and a local variable through
   the gem-root `VERSION` file (its trimmed content is the edit site).
   All three gems plan 4.2.3 and apply rewrites `version.rb`/`VERSION`.
   Anything else stays `non-canonical-version`, unpublishable.
6. **Maven `<profiles>` (gson, HikariCP) — expected subset.** Profile
   blocks are warned `ignored-section` (evaluation semantics).
7. **Maven parent-version tag templates.** These repos tag as
   `gson-parent-X.Y.Z` / `vX.Y.Z` rather than the default
   `{name}-v{version}`; the base resolves as initial without a
   `halyard.toml` template (the M2.7 replay-policy pattern).

No discovery parse error occurred after the RubyGems constructor fix; the
remaining gaps are modeled-subset boundaries and the shared-version
model question.

## Corpus replay — PyPI and Go modules cells (real public repositories)

Run on 2027-01-01 against small public repositories for the PyPI
(ADR-0056) and Go modules (ADR-0057) cells (full clones, read-only
replay through `halyard plan` / `apply`).

| Repository | History | Cell | Rows discovered | Outcome |
|---|---|---|---|---|
| `pallets/quart` | `f60ff61d` (`69` tags) | PyPI (PEP 621) | 1 (`Quart` @ `0.23.1` in `pyproject.toml`) | plans 0.23.2 (patch); `halyard apply` rewrote only the `version` line |
| `pallets/jinja` | `b09c8735` (`55` tags) | PyPI (PEP 621, `.dev` spelling) | 1 (`Jinja2` @ `3.2.0.dev`) | skipped `no_version` — the PEP 440 development spelling is non-canonical (ADR-0056 fail-closed posture), never rewritten |
| `spf13/cobra` | `7e347144` (`29` tags) | Go modules | 1 (`github.com/spf13/cobra`, tag-only) | base resolves at `v1.10.2`; plans 1.10.3 (patch) |
| `junegunn/fzf` | `f344eab2` (`183` tags) | Go modules + Docker | 1 Go row (`github.com/junegunn/fzf`) + 1 Docker row (`Dockerfile`) | Go row base resolves at `v0.77.0` with 0 unreleased commits (tip of the release tag) → `no_changes`; the root `Dockerfile` is a separate docker row skipped `no_version` |

No parser failure and no plan error on any of the four repositories.
On the quart copy, `halyard apply` rewrote only the `version` line and
then exited 1 in the offline lock refresh (`uv lock --offline` found the
repository's dependencies absent from the local uv cache, `E-LOCK-NATIVE`)
— an offline cache condition, not a patch error.
The PyPI static-version path plans and applies on a real `pyproject.toml`;
Pallets' development-version spelling (`3.2.0.dev`, normalized by PEP 440
to `.dev0`) stays non-canonical by the documented cell boundary; the Go
tag-only path resolves a real `v`-prefixed tag base and keeps the root
`Dockerfile` as its own docker row without disturbing the module row.
