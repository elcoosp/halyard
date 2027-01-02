# Error pages

Stable error codes (§15.4): every user-facing error variant carries a code
of the form `E-<AREA>-<NAME>` and gets a page in this directory with:

1. **What it means** — the exact condition.
2. **Cause** — why it happens.
3. **Fix** — what the user can do.
4. **Command** — a copy-pasteable command to diagnose or recover.

The rendered output goes through `miette` with the code as the report code;
the variant's rustdoc carries the stable code in its `code()` impl and the
module docs name the family's page directory — the pages are the human
surface, the codes the machine one (no `include_str!` linkage; a rustdoc
link would rot with the page paths).

## Index

| Code | Page | Area |
|---|---|---|
| `E-CFG-UNKNOWN-KEY` | [E-CFG-UNKNOWN-KEY.md](E-CFG-UNKNOWN-KEY.md) | config loader (M1.8) |
| `E-CFG-TAG-STYLE` | [E-CFG-TAG-STYLE.md](E-CFG-TAG-STYLE.md) | config tag template (M1.8) |
| `E-CFG-TOML` | [E-CFG-TOML.md](E-CFG-TOML.md) | config read/parse (M1.8) |
| `E-CFG-ENV` | [E-CFG-ENV.md](E-CFG-ENV.md) | config env layer (M1.8) |
| `E-CFG-MIGRATE` | [E-CFG-MIGRATE.md](E-CFG-MIGRATE.md) | foreign-config migration survey + `--write` refusals (M4.7) |
| `E-CFG-CHANNEL` | [E-CFG-CHANNEL.md](E-CFG-CHANNEL.md) | config prerelease channel name — repo-wide, branch bindings, `[[package]]` overrides (§10.3, ADR-0025/ADR-0026) |
| `E-EDIT-PATCHES` | [E-EDIT-PATCHES.md](E-EDIT-PATCHES.md) | edit patch validation (M1.4) |
| `E-EDIT-VERIFY` | [E-EDIT-VERIFY.md](E-EDIT-VERIFY.md) | edit re-parse verification (M1.4) |
| `E-EDIT-IO` | [E-EDIT-IO.md](E-EDIT-IO.md) | edit atomic write (M1.4) |
| `E-EDIT-UNREWRITABLE` | [E-EDIT-UNREWRITABLE.md](E-EDIT-UNREWRITABLE.md) | version requirement rewriter (M1.3, §A.2) |
| `E-TEST-FIXTURE` | [E-TEST-FIXTURE.md](E-TEST-FIXTURE.md) | test-support fixture failures |
| `E-DISC-IO` | [E-DISC-IO.md](E-DISC-IO.md) | discovery filesystem walk (M1.5) |
| `E-DISC-MANIFEST` | [E-DISC-MANIFEST.md](E-DISC-MANIFEST.md) | discovery manifest parse (M1.5) |
| `E-DISC-NESTED-WS` | [E-DISC-NESTED-WS.md](E-DISC-NESTED-WS.md) | discovery nested workspaces (M1.5) |
| `E-DISC-GLOB` | [E-DISC-GLOB.md](E-DISC-GLOB.md) | discovery member globs (M1.5) |
| `E-DISC-NO-PACKAGE` | [E-DISC-NO-PACKAGE.md](E-DISC-NO-PACKAGE.md) | discovery empty repo (M1.5) |
| `E-DISC-DUPLICATE` | [E-DISC-DUPLICATE.md](E-DISC-DUPLICATE.md) | discovery duplicate members (M1.5) |
| `E-DISC-LINK-UNKNOWN` | [E-DISC-LINK-UNKNOWN.md](E-DISC-LINK-UNKNOWN.md) | discovery polyglot links (M1.7) |
| `E-DISC-SPARSE` | [E-DISC-SPARSE.md](E-DISC-SPARSE.md) | sparse checkout hides committed manifests (M10) |
| `E-GRAPH-CYCLE` | [E-GRAPH-CYCLE.md](E-GRAPH-CYCLE.md) | workspace graph cycles (M1.7) |
| `E-GIT-OPEN` | [E-GIT-OPEN.md](E-GIT-OPEN.md) | git engine repo open (M2) |
| `E-GIT-HEAD` | [E-GIT-HEAD.md](E-GIT-HEAD.md) | git engine unborn HEAD (M2) |
| `E-GIT-SHALLOW` | [E-GIT-SHALLOW.md](E-GIT-SHALLOW.md) | git engine shallow clone (M2) |
| `E-GIT-REF` | [E-GIT-REF.md](E-GIT-REF.md) | git engine ref database (M2) |
| `E-GIT-OBJECT` | [E-GIT-OBJECT.md](E-GIT-OBJECT.md) | git engine object reads (M2) |
| `E-GIT-TAG` | [E-GIT-TAG.md](E-GIT-TAG.md) | git engine tag write path (M4.2b, §11.1 step 2) |
| `E-GIT-TAG-CONFLICT` | [E-GIT-TAG-CONFLICT.md](E-GIT-TAG-CONFLICT.md) | git engine release-tag conflict (M4.2b, §11.1 step 2) |
| `E-GIT-PUSH` | [E-GIT-PUSH.md](E-GIT-PUSH.md) | git engine tag-push effect (§11.1 step 2 / §11.2) |
| `E-GIT-FETCH` | [E-GIT-FETCH.md](E-GIT-FETCH.md) | git engine smart-minimal-fetch effect (§8.8, M4.6 step 1) |
| `E-GIT-CACHE` | [E-GIT-CACHE.md](E-GIT-CACHE.md) | git engine cache write-back durability (§8.7) |
| `E-GIT-CONTENT` | [E-GIT-CONTENT.md](E-GIT-CONTENT.md) | git engine §11.1 step-3 content machinery (M4.2 remainder) |
| `E-PLAN-CYCLE` | [E-PLAN-CYCLE.md](E-PLAN-CYCLE.md) | planner cycle (M1.9) |
| `E-PLAN-RELEASE-AS` | [E-PLAN-RELEASE-AS.md](E-PLAN-RELEASE-AS.md) | planner Release-As footer (M1.9) |
| `E-PLAN-UNREWRITABLE` | [E-PLAN-UNREWRITABLE.md](E-PLAN-UNREWRITABLE.md) | planner cascade rewriter (M1.9, A.2) |
| `E-PLAN-MAINTENANCE` | [E-PLAN-MAINTENANCE.md](E-PLAN-MAINTENANCE.md) | planner maintenance-line guard (§10.3, ADR-0027) |
| `E-PLAN-CHANGE-FILE` | [E-PLAN-CHANGE-FILE.md](E-PLAN-CHANGE-FILE.md) | planner change-file unknown package (§9.4, ADR-0028) |
| `E-PLAN-CONFLICT` | [E-PLAN-CONFLICT.md](E-PLAN-CONFLICT.md) | planner shared-site conflicting targets |
| `E-CFG-MAINTENANCE` | [E-CFG-MAINTENANCE.md](E-CFG-MAINTENANCE.md) | config maintenance-branch entry (§10.3, ADR-0027) |
| `E-CFG-INIT` | [E-CFG-INIT.md](E-CFG-INIT.md) | the `halyard init` zero-config scaffold refusals (§16.1/§16.2, ADR-0029) |
| `E-CFG-POLICY` | [E-CFG-POLICY.md](E-CFG-POLICY.md) | `[[policy]]` release-gate config validation (M12 step 1, ADR-0068) |
| `E-LOCK-PARSE` | [E-LOCK-PARSE.md](E-LOCK-PARSE.md) | lockfile patch seam (M3.2, §9.2 · M3.4, §9.3) |
| `E-LOCK-NATIVE` | [E-LOCK-NATIVE.md](E-LOCK-NATIVE.md) | native lockfile refresh fallback (M3.2, §9.2 rule 4 · M3.4, §9.3) |
| `E-CACHE-OPEN` | [E-CACHE-OPEN.md](E-CACHE-OPEN.md) | cache open (M2.5) |
| `E-CACHE-HEADER` | [E-CACHE-HEADER.md](E-CACHE-HEADER.md) | cache header validation (M2.5) |
| `E-CACHE-IO` | [E-CACHE-IO.md](E-CACHE-IO.md) | cache read/write/fsync (M2.5) |
| `E-CACHE-LOCK` | [E-CACHE-LOCK.md](E-CACHE-LOCK.md) | cache advisory lock (M2.5) |
| `E-CHLOG-STYLE` | [E-CHLOG-STYLE.md](E-CHLOG-STYLE.md) | changelog style (M3.x) |
| `E-CHLOG-TEMPLATE` | [E-CHLOG-TEMPLATE.md](E-CHLOG-TEMPLATE.md) | changelog user template (M3.5) |
| `E-CHLOG-FILE` | [E-CHLOG-FILE.md](E-CHLOG-FILE.md) | changelog existing file (M3.x) |
| `E-CHLOG-PRBODY` | [E-CHLOG-PRBODY.md](E-CHLOG-PRBODY.md) | Release-PR body / embedded plan (M4.3a, §11.3) |
| `E-CHLOG-CHANGE-FILE` | [E-CHLOG-CHANGE-FILE.md](E-CHLOG-CHANGE-FILE.md) | change-file front-matter grammar (§9.4, ADR-0028) |
| `E-CLI-CWD` | [E-CLI-CWD.md](E-CLI-CWD.md) | CLI -C handling (M1.10) |
| `E-CLI-BENCH` | [E-CLI-BENCH.md](E-CLI-BENCH.md) | CLI `bench` zero-iteration refusal (§16.2, ADR-0042) |
| `E-CLI-RENDER` | [E-CLI-RENDER.md](E-CLI-RENDER.md) | CLI stable output rendering (M1.10) |
| `E-CLI-NO-PACKAGE` | [E-CLI-NO-PACKAGE.md](E-CLI-NO-PACKAGE.md) | CLI explain target (M1.10) |
| `E-CLI-TITLE` | [E-CLI-TITLE.md](E-CLI-TITLE.md) | CLI PR-title lint (M4.3 `check`, §11.6) |
| `E-CLI-COMMIT` | [E-CLI-COMMIT.md](E-CLI-COMMIT.md) | pending commit type is a near-miss of a known release type — the `check --commits` typo gate refuses |
| `E-CLI-COMMENT` | [E-CLI-COMMENT.md](E-CLI-COMMENT.md) | CLI check-comment mode (M4.5 step 1, §11.6) |
| `E-CLI-PR` | [E-CLI-PR.md](E-CLI-PR.md) | CLI live Release-PR decline (M4.2b `pr --dry`) |
| `E-CLI-RELEASE` | [E-CLI-RELEASE.md](E-CLI-RELEASE.md) | **retired** — the live release shell reports tag/push rows through their engine codes (`E-GIT-*`, `E-FORGE-*`); no code emits this since M4.2b landed, kept for history |
| `E-FORGE-AUTH` | [E-FORGE-AUTH.md](E-FORGE-AUTH.md) | forge credentials (M4.1a, §11.4; token + App modes since M4.1c) |
| `E-FORGE-TRANSPORT` | [E-FORGE-TRANSPORT.md](E-FORGE-TRANSPORT.md) | Forge transport failure — connection, 5xx, unreadable response (M4.1b) |
| `E-FORGE-RATE-LIMIT` | [E-FORGE-RATE-LIMIT.md](E-FORGE-RATE-LIMIT.md) | forge throttling (M4.1a; retryable, reported as an application error) |
| `E-FORGE-CONFLICT` | [E-FORGE-CONFLICT.md](E-FORGE-CONFLICT.md) | forge CAS precondition (M4.1a, §11.2) |
| `E-FORGE-REQUEST` | [E-FORGE-REQUEST.md](E-FORGE-REQUEST.md) | forge spec validation (M4.1a) |
| `E-FORGE-UNSUPPORTED` | [E-FORGE-UNSUPPORTED.md](E-FORGE-UNSUPPORTED.md) | forge capability decline (M4.1a) |
| `E-FORGE-BUDGET` | [E-FORGE-BUDGET.md](E-FORGE-BUDGET.md) | per-run forge call budget exhausted by the governor (M5.5, §11.5) |
| `E-REG-NAME` | [E-REG-NAME.md](E-REG-NAME.md) | registry probe invalid package name (M5.1, §13) |
| `E-REG-IO` | [E-REG-IO.md](E-REG-IO.md) | registry probe transport failure (M5.1, §13) |
| `E-REG-PROTOCOL` | [E-REG-PROTOCOL.md](E-REG-PROTOCOL.md) | registry probe uninterpretable response (M5.1, §13) |
| `E-PUB-PLAN` | [E-PUB-PLAN.md](E-PUB-PLAN.md) | publish plan validation refused (M5.2, §13/I8) |
| `E-PUB-ORDER` | [E-PUB-ORDER.md](E-PUB-ORDER.md) | publish target dependency cycle (M5.2, §13 step 1) |
| `E-PUB-REGISTRY` | [E-PUB-REGISTRY.md](E-PUB-REGISTRY.md) | publish registry routing gap (M5.2, §13 step 2) |
| `E-PUB-EFFECT` | [E-PUB-EFFECT.md](E-PUB-EFFECT.md) | publish tool failure row (M5.2, §13.7) |
| `E-PUB-AUTH` | [E-PUB-AUTH.md](E-PUB-AUTH.md) | publish token present-but-empty refused before any spawn (M5.3 step 1, ADR-0019); the OIDC context detection + exchange refusals (M5.3 step 3, ADR-0031); the npm provenance runtime refusal (M5.3 step 6, ADR-0033) |
| `E-CLI-PUBLISH` | [E-CLI-PUBLISH.md](E-CLI-PUBLISH.md) | `publish` live mode contradicts `--offline` (M5.2) |
| `E-CLI-GRAPH` | [E-CLI-GRAPH.md](E-CLI-GRAPH.md) | CLI `graph --compare` tool-graph read/parse refusal (M10 step 3) |
| `E-CLI-GATES` | [E-CLI-GATES.md](E-CLI-GATES.md) | CLI `check --gates` empty-policy / clock refusal (M12 step 1, ADR-0068) |
| `E-PLUGIN-READ` | [E-PLUGIN-READ.md](E-PLUGIN-READ.md) | plugin host: the plugin path could not be read (M9 step 1, ADR-0075) |
| `E-PLUGIN-LOAD` | [E-PLUGIN-LOAD.md](E-PLUGIN-LOAD.md) | plugin host: the bytes are not a loadable WebAssembly component (M9 step 1, ADR-0075) |
| `E-PLUGIN-CAP` | [E-PLUGIN-CAP.md](E-PLUGIN-CAP.md) | plugin host: the component imports a capability the sandbox does not grant (M9 step 1, ADR-0075) |
| `E-PLUGIN-CONTRACT` | [E-PLUGIN-CONTRACT.md](E-PLUGIN-CONTRACT.md) | plugin host: the component breaks the `halyard:plugin` contract or declares an invalid descriptor (M9 step 1, ADR-0075) |
| `E-PLUGIN-FUEL` | [E-PLUGIN-FUEL.md](E-PLUGIN-FUEL.md) | plugin host: the plugin exhausted its fuel budget (M9 step 1, ADR-0075) |
| `E-PLUGIN-API` | [E-PLUGIN-API.md](E-PLUGIN-API.md) | plugin host: the plugin declares another `halyard:plugin` api version (M9 step 1, ADR-0075) |
| `E-PLUGIN-INDEX` | [E-PLUGIN-INDEX.md](E-PLUGIN-INDEX.md) | plugin host: the registry index is malformed or disagrees with the declared descriptor (M9 step 2, ADR-0076) |
| `E-PLUGIN-DIGEST` | [E-PLUGIN-DIGEST.md](E-PLUGIN-DIGEST.md) | plugin host: the component's sha256 differs from the digest the index pins (M9 step 2, ADR-0076) |
| `E-PLUGIN-NOT-INDEXED` | [E-PLUGIN-NOT-INDEXED.md](E-PLUGIN-NOT-INDEXED.md) | plugin host: the plugin's declared name has no entry in the index (M9 step 2, ADR-0076) |
| `E-ACTION-OUTPUT` | [E-ACTION-OUTPUT.md](E-ACTION-OUTPUT.md) | action-output seam: an output name/value the GITHUB_OUTPUT grammar cannot carry verbatim, or the sink is unwritable (§12 step 1, ADR-0037) |
| `E-ACTION-SUMMARY` | [E-ACTION-SUMMARY.md](E-ACTION-SUMMARY.md) | action-output seam: the §12 job summary has no GITHUB_STEP_SUMMARY sink or the sink is unwritable (§12 step 1, ADR-0037) |
| `E-ACTION-PLAN` | [E-ACTION-PLAN.md](E-ACTION-PLAN.md) | action-output seam: the canonical plan file cannot be written (§12 step 1, ADR-0037) |
| `E-ACTION-DISTRIBUTION` | [E-ACTION-DISTRIBUTION.md](E-ACTION-DISTRIBUTION.md) | §12 composite distribution: a checksum line, release asset, runner platform or template shape the distribution grammar cannot pin (M5.4 own-artifact slice, ADR-0052) |

## Extension policy

- New user-facing error variants **must** land with their page in the same
  PR (checked by review — the same discipline as the layer table, which
  errors an unknown crate: an unknown code fails the review pass through
  the index above, which is kept bidirectionally exact against the
  `code()` implementations).
- Test-infrastructure errors (like `E-TEST-FIXTURE`) are outside §15.4's
  user taxonomy but still carry stable codes so CI logs stay greppable.
- Codes are never reused or renumbered; a removed variant's page stays as
  "retired".
