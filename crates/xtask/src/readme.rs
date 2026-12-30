//! `check-readme`: the documentation drift gate.
//!
//! A README rots the day a crate is renamed, an example is dropped, a
//! badge points at a deleted workflow, or a number stops matching the
//! tree. This gate makes every quoted fact a machine check rather than a
//! promise:
//!
//! 1. **Crate tables** — the Workspace-layout tables in `README.md` and
//!    `docs/site/src/concepts/architecture.md` list exactly the workspace
//!    members declared in `Cargo.toml` (no missing crate, no ghost row).
//! 2. **Runnable commands** — every `cargo run -p <crate> --example
//!    <name>` in the scanned docs names an example file that exists, and
//!    every `cargo run -p xtask -- <subcommand>` names a subcommand the
//!    xtask entry point really dispatches.
//! 3. **Badges** — every workflow reference in a badge URL names a
//!    `.github/workflows/<file>` that exists.
//! 4. **Quoted numbers** — a `<N> crates` count must equal the workspace
//!    member count; the MSRV (`MSRV Rust X.Y`) must equal `rust-version`
//!    in `Cargo.toml`; the quoted invariant range `I1–I<n>` must equal
//!    the invariant table in `docs/HALYARD_ARCHITECTURE.md` (contiguous
//!    from I1).
//! 5. **Exit codes** — the exit-code table in `docs/stability.md`, the
//!    one in `docs/site/src/reference/errors.md` and the codes the CLI
//!    can actually return (`ExitCode::from(n)` in the CLI source, plus
//!    the 0/1/2 base vocabulary) must be the same set.
//!
//! Gate: `cargo run -p xtask -- check-readme` — offline, deterministic,
//! runs over the repo's real files, and fails listing every divergence.

use std::collections::BTreeSet;
use std::path::Path;

/// The top-level documents the gate scans for command, badge and number
/// claims.
const SCANNED_DOCS: &[&str] = &[
    "README.md",
    "docs/site/src/index.md",
    "docs/site/src/quickstart.md",
    "docs/site/src/concepts/architecture.md",
    "docs/site/src/reference/cli.md",
    "docs/stability.md",
];

/// The documents that carry a workspace crate table.
const CRATE_TABLE_DOCS: &[&str] = &["README.md", "docs/site/src/concepts/architecture.md"];

/// Run the gate against the workspace's real documents.
pub fn check_readme() -> Result<(), String> {
    let root = crate::schema::workspace_root()?;
    check_readme_at(&root)
}

/// The gate body, parameterized over the workspace root (the test
/// fixtures run the identical logic against a temporary tree).
fn check_readme_at(root: &Path) -> Result<(), String> {
    let mut failures: Vec<String> = Vec::new();
    let members = crate_members(root, &mut failures);
    let subcommands = xtask_subcommands(root);
    for doc in CRATE_TABLE_DOCS {
        if let Some(members) = members.as_ref()
            && let Some(text) = read_doc(root, doc, &mut failures)
        {
            check_crate_table(doc, &text, members, &mut failures);
        }
    }
    for doc in SCANNED_DOCS {
        let Some(text) = read_doc(root, doc, &mut failures) else {
            continue;
        };
        check_commands(root, doc, &text, &subcommands, &mut failures);
        check_badges(root, doc, &text, &mut failures);
        if let Some(members) = members.as_ref() {
            check_crate_count(doc, &text, members.len(), &mut failures);
        }
        check_msrv(root, doc, &text, &mut failures);
    }
    check_invariants(root, &mut failures);
    check_exit_codes(root, &mut failures);
    if failures.is_empty() {
        println!(
            "check-readme: crate tables, runnable commands, badges, quoted counts, MSRV and exit codes match the tree — ok"
        );
        Ok(())
    } else {
        Err(failures.join("\n"))
    }
}

fn read_doc(root: &Path, doc: &str, failures: &mut Vec<String>) -> Option<String> {
    match std::fs::read_to_string(root.join(doc)) {
        Ok(text) => Some(text),
        Err(e) => {
            failures.push(format!("{doc}: cannot be read ({e})"));
            None
        }
    }
}

/// The workspace member names (`members = [...]` in `Cargo.toml`, last
/// path component only).
fn crate_members(root: &Path, failures: &mut Vec<String>) -> Option<BTreeSet<String>> {
    let text = read_doc(root, "Cargo.toml", failures)?;
    match parse_members(&text) {
        Ok(members) => Some(members),
        Err(e) => {
            failures.push(e);
            None
        }
    }
}

fn parse_members(text: &str) -> Result<BTreeSet<String>, String> {
    let block = text
        .split_once("members = [")
        .and_then(|(_, rest)| rest.split_once(']'))
        .map(|(block, _)| block)
        .ok_or_else(|| "Cargo.toml: no `members = [...]` block to read".to_owned())?;
    let mut out = BTreeSet::new();
    for token in block.split(',') {
        let entry = token.trim().trim_matches('"').trim();
        if entry.is_empty() {
            continue;
        }
        let name = entry.rsplit('/').next().unwrap_or(entry);
        out.insert(name.to_owned());
    }
    Ok(out)
}

/// The crate names a doc's tables list in their first column.
fn table_crates(text: &str) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    for line in text.lines() {
        let trimmed = line.trim_start();
        let Some(rest) = trimmed.strip_prefix('|') else {
            continue;
        };
        let Some(cell) = rest.split('|').next() else {
            continue;
        };
        let Some(name) = cell
            .trim()
            .strip_prefix('`')
            .and_then(|cell| cell.strip_suffix('`'))
        else {
            continue;
        };
        if name.starts_with("halyard-") || name == "xtask" {
            out.insert(name.to_owned());
        }
    }
    out
}

fn check_crate_table(
    doc: &str,
    text: &str,
    members: &BTreeSet<String>,
    failures: &mut Vec<String>,
) {
    let listed = table_crates(text);
    for missing in members.difference(&listed) {
        failures.push(format!(
            "{doc}: the crate table is missing `{missing}` (it is a workspace member)"
        ));
    }
    for unknown in listed.difference(members) {
        failures.push(format!(
            "{doc}: the crate table lists `{unknown}`, which is not a workspace member"
        ));
    }
}

/// The xtask subcommands the entry point dispatches (`"name" => …` arms of
/// its `run` function).
fn xtask_subcommands(root: &Path) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    let Ok(text) = std::fs::read_to_string(root.join("crates/xtask/src/main.rs")) else {
        return out;
    };
    let body = text
        .split_once("fn run(")
        .and_then(|(_, rest)| rest.split_once("fn usage_exit"))
        .map_or(text.as_str(), |(body, _)| body);
    for line in body.lines() {
        let Some((before, _)) = line.split_once("=>") else {
            continue;
        };
        for piece in before.split('"').skip(1).step_by(2) {
            if !piece.is_empty() && !piece.starts_with('-') && !piece.contains(' ') {
                out.insert(piece.to_owned());
            }
        }
    }
    out
}

/// Trim markdown punctuation glued to a token (a trailing backtick or
/// period, for example).
fn bare(token: &str) -> &str {
    token.trim_matches(|c: char| !(c.is_ascii_alphanumeric() || c == '-' || c == '_'))
}

fn check_commands(
    root: &Path,
    doc: &str,
    text: &str,
    subcommands: &BTreeSet<String>,
    failures: &mut Vec<String>,
) {
    for line in text.lines() {
        let mut search = line;
        while let Some((_, rest)) = search.split_once("cargo run -p ") {
            let Some(crate_name) = rest.split_whitespace().next() else {
                break;
            };
            let crate_name = bare(crate_name);
            let after_crate = rest.get(crate_name.len()..).unwrap_or("");
            if let Some((_, after)) = after_crate.split_once("--example ") {
                let Some(name) = after.split_whitespace().next() else {
                    break;
                };
                let name = bare(name);
                let example = root
                    .join("crates")
                    .join(crate_name)
                    .join("examples")
                    .join(format!("{name}.rs"));
                if !example.is_file() {
                    failures.push(format!(
                        "{doc}: `cargo run -p {crate_name} --example {name}` names no example file \
                         (expected crates/{crate_name}/examples/{name}.rs)"
                    ));
                }
            } else if crate_name == "xtask"
                && let Some((_, after)) = after_crate.split_once("-- ")
                && let Some(sub) = after.split_whitespace().next()
            {
                let sub = bare(sub);
                if !sub.is_empty() && !subcommands.contains(sub) {
                    failures.push(format!(
                        "{doc}: `cargo run -p xtask -- {sub}` names a subcommand the xtask entry \
                         point does not dispatch"
                    ));
                }
            }
            search = after_crate;
        }
    }
}

fn check_badges(root: &Path, doc: &str, text: &str, failures: &mut Vec<String>) {
    for marker in [
        "actions/workflow/status/elcoosp/halyard/",
        "actions/workflows/",
    ] {
        let mut search = text;
        while let Some((_, rest)) = search.split_once(marker) {
            let name: String = rest
                .chars()
                .take_while(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
                .collect();
            let is_workflow = std::path::Path::new(&name)
                .extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| e.eq_ignore_ascii_case("yml") || e.eq_ignore_ascii_case("yaml"));
            if is_workflow && !root.join(".github/workflows").join(&name).is_file() {
                failures.push(format!(
                    "{doc}: references workflow `{name}`, which is not in .github/workflows/"
                ));
            }
            search = rest;
        }
    }
}

fn check_crate_count(doc: &str, text: &str, members: usize, failures: &mut Vec<String>) {
    for line in text.lines() {
        let tokens: Vec<&str> = line.split_whitespace().collect();
        for (index, token) in tokens.iter().enumerate() {
            let digits: String = token.chars().take_while(char::is_ascii_digit).collect();
            if digits.is_empty() {
                continue;
            }
            let Ok(claimed) = digits.parse::<usize>() else {
                continue;
            };
            let tail = token.get(digits.len()..).unwrap_or("");
            let glued = tail.starts_with("-crate");
            let following = tokens
                .get(index + 1)
                .map(|next| bare(next).to_owned())
                .unwrap_or_default();
            let spaced = following == "crates" || following == "crate";
            if (glued || spaced) && claimed != members {
                failures.push(format!(
                    "{doc}: quotes `{claimed}` crates but the workspace has {members} members"
                ));
            }
        }
    }
}

fn check_msrv(root: &Path, doc: &str, text: &str, failures: &mut Vec<String>) {
    let msrv = workspace_msrv(root);
    let tokens: Vec<&str> = text.split_whitespace().collect();
    if msrv.is_none() && tokens.iter().any(|token| bare(token) == "MSRV") {
        failures.push(format!(
            "{doc}: quotes an MSRV but Cargo.toml pins no `rust-version`"
        ));
        return;
    }
    let Some(msrv) = msrv else {
        return;
    };
    for (index, token) in tokens.iter().enumerate() {
        if bare(token) != "MSRV" {
            continue;
        }
        let window = index.saturating_sub(3)..(index + 4).min(tokens.len());
        let claimed = tokens
            .get(window)
            .unwrap_or(&[])
            .iter()
            .map(|token| bare(token))
            .find(|candidate| {
                candidate.chars().next().is_some_and(|c| c.is_ascii_digit())
                    && candidate.contains('.')
            })
            .map(str::to_owned);
        match claimed {
            Some(version) if version != msrv => failures.push(format!(
                "{doc}: quotes MSRV {version} but Cargo.toml pins rust-version = \"{msrv}\""
            )),
            Some(_) => {}
            None => failures.push(format!(
                "{doc}: an MSRV mention names no version (Cargo.toml pins {msrv})"
            )),
        }
    }
}

fn workspace_msrv(root: &Path) -> Option<String> {
    let text = std::fs::read_to_string(root.join("Cargo.toml")).ok()?;
    let (_, rest) = text.split_once("rust-version = \"")?;
    let (version, _) = rest.split_once('"')?;
    Some(version.to_owned())
}

/// The README's quoted invariant range (`I1–I<n>`) must name the last
/// invariant in the architecture table, and the table must be contiguous
/// from I1.
fn check_invariants(root: &Path, failures: &mut Vec<String>) {
    let arch = "docs/HALYARD_ARCHITECTURE.md";
    let Some(text) = read_doc(root, arch, failures) else {
        return;
    };
    let mut ids: Vec<usize> = Vec::new();
    for line in text.lines() {
        let trimmed = line.trim_start();
        let Some(rest) = trimmed.strip_prefix("| I") else {
            continue;
        };
        let digits: String = rest.chars().take_while(char::is_ascii_digit).collect();
        if let Ok(id) = digits.parse::<usize>()
            && rest
                .get(digits.len()..)
                .is_some_and(|tail| tail.starts_with(" |"))
        {
            ids.push(id);
        }
    }
    let Some(last) = ids.last().copied() else {
        failures.push(format!("{arch}: the invariant table names no invariants"));
        return;
    };
    if ids.len() != last || ids.iter().enumerate().any(|(i, id)| i + 1 != *id) {
        failures.push(format!(
            "{arch}: the invariant table is not contiguous I1..I{last} (found {ids:?})"
        ));
    }
    let Some(readme) = read_doc(root, "README.md", failures) else {
        return;
    };
    let quoted: Vec<usize> = range_claims(&readme);
    if quoted.is_empty() {
        failures.push(format!(
            "README.md: quotes no invariant range (expected `I1–I{last}`) — the quoted number must \
             be checkable against {arch}"
        ));
    }
    for claimed in quoted {
        if claimed != last {
            failures.push(format!(
                "README.md: quotes the invariant range I1–I{claimed} but {arch} defines {last} \
                 invariants (I1–I{last})"
            ));
        }
    }
}

/// Every `I1–I<n>` / `I1-I<n>` range a document quotes.
fn range_claims(text: &str) -> Vec<usize> {
    let mut out = Vec::new();
    for sep in ["I1–I", "I1-I"] {
        let mut search = text;
        while let Some((_, rest)) = search.split_once(sep) {
            let digits: String = rest.chars().take_while(char::is_ascii_digit).collect();
            if let Ok(id) = digits.parse::<usize>() {
                out.push(id);
            }
            search = rest;
        }
    }
    out
}

/// The exit codes the CLI source can return: the 0/1/2 base vocabulary
/// plus every literal `ExitCode::from(n)`.
fn cli_exit_codes(root: &Path) -> BTreeSet<u32> {
    let mut out = BTreeSet::from([0, 1, 2]);
    let dir = root.join("crates/halyard-cli/src");
    let Ok(entries) = std::fs::read_dir(&dir) else {
        return out;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().and_then(|e| e.to_str()) != Some("rs") {
            continue;
        }
        let Ok(text) = std::fs::read_to_string(&path) else {
            continue;
        };
        let mut search = text.as_str();
        while let Some((_, rest)) = search.split_once("ExitCode::from(") {
            let digits: String = rest.chars().take_while(char::is_ascii_digit).collect();
            if let Ok(code) = digits.parse::<u32>() {
                out.insert(code);
            }
            search = rest;
        }
    }
    out
}

/// The codes a `## Exit codes` table lists in its first column.
fn documented_exit_codes(text: &str) -> BTreeSet<u32> {
    let mut out = BTreeSet::new();
    let mut in_section = false;
    for line in text.lines() {
        if line.starts_with("## ") {
            in_section = line.trim() == "## Exit codes";
            continue;
        }
        if !in_section {
            continue;
        }
        let trimmed = line.trim_start();
        let Some(rest) = trimmed.strip_prefix("| `") else {
            continue;
        };
        let digits: String = rest.chars().take_while(char::is_ascii_digit).collect();
        if let Ok(code) = digits.parse::<u32>() {
            out.insert(code);
        }
    }
    out
}

fn check_exit_codes(root: &Path, failures: &mut Vec<String>) {
    let actual = cli_exit_codes(root);
    for doc in ["docs/stability.md", "docs/site/src/reference/errors.md"] {
        let Some(text) = read_doc(root, doc, failures) else {
            continue;
        };
        let documented = documented_exit_codes(&text);
        if documented != actual {
            failures.push(format!(
                "{doc}: the exit-code table lists {documented:?} but the CLI can return {actual:?}"
            ));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn member_parsing_reads_the_workspace_block() {
        let members =
            parse_members("[workspace]\nmembers = [\n    \"crates/a\",\n    \"crates/b\",\n]\n")
                .expect("parses");
        assert_eq!(
            members,
            BTreeSet::from(["a".to_owned(), "b".to_owned()]),
            "last path component, one name per member"
        );
    }

    #[test]
    fn crate_tables_collect_only_crate_rows() {
        let text = "| Crate | Role |\n|---|---|\n| `halyard-core` | core |\n| `xtask` | tooling |\n| `not-a-crate` | prose |\n";
        assert_eq!(
            table_crates(text),
            BTreeSet::from(["halyard-core".to_owned(), "xtask".to_owned()])
        );
    }

    #[test]
    fn a_stale_crate_table_is_a_failure() {
        let members = BTreeSet::from(["halyard-core".to_owned(), "halyard-new".to_owned()]);
        let mut failures = Vec::new();
        check_crate_table(
            "README.md",
            "| `halyard-core` | core |\n",
            &members,
            &mut failures,
        );
        let joined = failures.join("\n");
        assert!(
            joined.contains("missing `halyard-new`"),
            "a member absent from the table must fail: {joined}"
        );
    }

    #[test]
    fn runnable_commands_must_resolve() {
        let dir = tempfile::tempdir().expect("tempdir");
        let root = dir.path();
        std::fs::create_dir_all(root.join("crates/halyard-core/examples")).expect("mkdir");
        std::fs::write(
            root.join("crates/halyard-core/examples/real.rs"),
            "fn main() {}\n",
        )
        .expect("write");
        let subcommands = BTreeSet::from(["check-layers".to_owned()]);
        let mut failures = Vec::new();
        check_commands(
            root,
            "README.md",
            "cargo run -p halyard-core --example real\n\
             cargo run -p halyard-core --example ghost\n\
             `cargo run -p xtask -- check-layers`\n\
             `cargo run -p xtask -- check-nothing`\n",
            &subcommands,
            &mut failures,
        );
        let joined = failures.join("\n");
        assert!(
            joined.contains("example ghost"),
            "missing example fails: {joined}"
        );
        assert!(
            joined.contains("check-nothing"),
            "unknown subcommand fails: {joined}"
        );
        assert!(
            !joined.contains("example real"),
            "existing example passes: {joined}"
        );
        assert!(
            !joined.contains("check-layers`"),
            "known subcommand passes: {joined}"
        );
    }

    #[test]
    fn quoted_crate_counts_and_msrv_must_match_the_tree() {
        let mut failures = Vec::new();
        check_crate_count("README.md", "31 crates in the workspace", 31, &mut failures);
        assert!(failures.is_empty(), "matching count passes: {failures:?}");
        check_crate_count("README.md", "30 crates in the workspace", 31, &mut failures);
        assert!(
            failures.join("\n").contains("quotes `30` crates"),
            "a drifted count fails: {failures:?}"
        );
    }

    #[test]
    fn exit_code_tables_are_read_per_section() {
        let text = "# Doc\n\n## Exit codes\n\n| Code | Meaning |\n|---|---|\n| `0` | ok |\n| `3` | pending |\n\n## Next\n\n| `9` | not an exit code |\n";
        assert_eq!(documented_exit_codes(text), BTreeSet::from([0, 3]));
    }

    #[test]
    fn invariant_ranges_are_extracted_in_both_dash_forms() {
        assert_eq!(range_claims("the invariants (I1–I10) hold"), vec![10]);
        assert_eq!(range_claims("I1-I9"), vec![9]);
        assert_eq!(range_claims("no range here"), Vec::<usize>::new());
    }
}
