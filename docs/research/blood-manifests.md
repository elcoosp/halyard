# Blood ecosystem grammars (VERIFIED)

Researched 2026-12-28 against the Blood toolchain **0.0.25** (`blood guide
packages`, `~/.blood/toolchains/v0.0.25/share/skill/SKILL.md`) and the real
Blood repositories on disk (`coag`, `glotte`, `thrombin`, `clot`, `bjv`,
`trabecule`, `aorte`, `camarilla`, `fibrine`, `cicatrix`, `bsx`, …).

## 1. Manifest shape (`package.blood`, `workspace.blood`)

Quotes from `blood guide packages`:

> One `package.blood` per package; `workspace.blood` groups members.

> Only `name` is required: up to 128 ASCII letters, digits, `_`, `-` and `.`,
> such as `app` or `ui.app`. Each part between dots starts with a letter or
> `_`.

```blood
Package {
    name: "app"
    version: "0.1.0"
    deps: [
        Dep { name: "regex", source: .Blood }
    ]
    test_deps: [Dep { name: "verify", source: .Blood }]
}
```

> `Workspace { members: ["app", "pkg/*"] }`

> `members` is required (`pkg/*` is one level, `pkg/**` all). Optional:
> `grants`, `toolchain` (below), `default` (no effect yet).

Real workspace files confirm the block grammar (`Workspace { ... }`), with
`members`, `toolchain` and `grants` rows (coag, glotte, thrombin, clot, bjv),
comments only as `//` / `///` lines.

## 2. Sources and dependency pins

> **Sources:** `.Blood` fetches at your compiler's `vX.Y.Z` tag. `.Path {
> path: "../shared" }` names a workspace folder relative to this package;
> without `source`, find the member by name. `.Git { url, tag | branch | rev,
> path? }` names a repository (`path` picks a subfolder). `package.lock` pins
> contents.

Real rows: `Dep { name: "glotte.data", caps: [] }` (by name),
`Dep { name: "coag.corpus", source: .Path { path: "corpus" } }` (path),
`Dep { name: "coag.campaign", source: .Git { url: "https://github.com/elcoosp/coag",
rev: "v0.1.0", path: "campaign" } }` (git pin), `Dep { name: "decimal",
source: .Blood }` (toolchain package).

## 3. Distribution and versioning

> **Publishing:** there's no central registry. Run `blood new mylib --lib`,
> push it to Git and tag it (`git tag v0.1.0 && git push --tags`). Others add
> `github:owner/mylib@v0.1.0`, with `--path` for a folder in a bigger
> repository.

There is **no registry** and the release artifact is the repository tag
`vX.Y.Z`. One tag covers the whole repository: a subfolder package is pinned
through the same repo tag plus `--path` (`blood pkg add
github:elcoosp/coag@v0.1.0 --path campaign --name coag.campaign`), never a
subdirectory tag.

The `version:` row in `package.blood` is optional and **not maintained** in the
real libraries: `glotte/package.blood` says `version: "0.1.0"` at tags
`v0.1.0`, `v0.4.0` and `v0.5.0`; `clot`'s member manifests carry no `version:`
row at all. Tags observed on disk: `clot` v0.1.0..v0.15.0, `glotte`
v0.1.0..v0.5.0, `trabecule` v0.1.0..v0.7.5, `camarilla` v0.1.0..v0.8.0,
`aorte` v0.1.0..v0.1.1, `coag`/`thrombin` v0.1.0; `bjv`, `fibrine`, `cicatrix`
and `bsx` are untagged.

The `VERSION` files found in some repositories (`bjv`: `0.0.23`, `coag`:
`0.0.23`) do not track the package version nor the pinned toolchain (coag's
`workspace.blood` pins `toolchain: "0.0.25"`); they are ignored.

## 4. Toolchain pin and lockfile

> `toolchain: "X.Y.Z"` pins the compiler (no `v`; if too old, the error names
> the oldest allowed). Put it in `workspace.blood`, or `package.blood` without
> a workspace.

`package.lock` is a Blood block literal (`Lock { deps: [ LockedDep { name, url,
version, ref, commit, hash, path, deps, caps } ] }`) listing **external**
fetched packages only (e.g. `aorte` pinned at `refs/tags/v0.1.1`). Workspace
members never appear in it, so a member version move never rewrites it; the
native refresh is `blood pkg lock`.

## 5. Changelog

The real repositories keep one repo-root `CHANGELOG.md` (`## v0.5.0 — …` in
glotte, `## v0.1.0 — 2026-12-27` in coag, `## [0.15.0] — 2026-12-27` in clot).
There is no per-package changelog file.
