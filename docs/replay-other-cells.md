# Corpus replay — Maven/Gradle, RubyGems cells (real public repositories)

Run on 2026-12-31/2027-01-01 against small public repositories for the
remaining M8 cells (network-bound clone, read-only replay).

| Repository | Pinned commit | Cell | Rows discovered | Outcome |
|---|---|---|---|---|
| `brettwooldridge/HikariCP` | `2985` commits, 103 tags | Maven | 1 (`HikariCP` @ `7.1.1-SNAPSHOT`) | plans 7.2.0 (feat) |
| `google/gson` | `2296` commits, 28 tags | Maven (multi-module) | 8 rows, all inherited `2.15.1-SNAPSHOT` | `E-PLAN-CONFLICT` on the shared parent version site (modules caught up in `2.15.1` and `2.16.0` bumps) |
| `mockk/mockk` | `3281` commits, 107 tags | Gradle (Kotlin, multi-project) | all modules @ `1.14.14-SNAPSHOT` from shared `gradle.properties` | `E-PLAN-CONFLICT` on the shared props site (mixed minor/patch bumps) |
| `rack/rack` | `3496` commits, 34 tags | RubyGems | 1 (`rack`, no canonical version) | skipped `no_version` |
| `sinatra/sinatra` | `4700` commits, 88 tags | RubyGems | 3 gems (`sinatra`, `sinatra-contrib`, `rack-protection`) | skipped `no_version` |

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
3. **Shared version sites refuse mixed bumps (gson, mockk) — faithful.**
   Multi-module Maven builds inherit the root `pom.xml` version and
   multi-project Gradle builds read a shared `gradle.properties`
   `version`; when modules get different bump levels the new
   `E-PLAN-CONFLICT` refuses the plan instead of letting the last write
   win. A synchronized-version model (one release for all modules sharing
   a site) is the recorded-open follow-up.
4. **Maven `-SNAPSHOT` current versions (HikariCP, gson, mockk).** A
   `-SNAPSHOT` version parses as semver prerelease and plans a release
   (HikariCP `7.1.1-SNAPSHOT` → `7.2.0`). Recorded as a strategy
   question: Maven's `SNAPSHOT` is a build qualifier, not a release tag.
5. **RubyGems dynamic versions (rack, sinatra) — expected subset.** Rack's
   gemspec assigns `Rack::VERSION` from `lib/rack/version.rb`; Sinatra
   reads a `VERSION` file. Both are non-literal rows (warned
   `non-canonical-version`, unpublishable). Reading a `lib/<gem>/version.rb`
   constant is the recorded-open follow-up.
6. **Maven `<profiles>` (gson, HikariCP) — expected subset.** Profile
   blocks are warned `ignored-section` (evaluation semantics).
7. **Maven parent-version tag templates.** These repos tag as
   `gson-parent-X.Y.Z` / `vX.Y.Z` rather than the default
   `{name}-v{version}`; the base resolves as initial without a
   `halyard.toml` template (the M2.7 replay-policy pattern).

No discovery parse error occurred after the RubyGems constructor fix; the
remaining gaps are modeled-subset boundaries and the shared-version
model question.
