//! The CODEOWNERS grammar subset behind the `[[policy]]` `codeowners`
//! gate (M12 step 3, ADR-0070).
//!
//! GitHub's CODEOWNERS file is a list of `pattern owner…` lines matched
//! against repo-relative paths; **the last matching rule wins**. This
//! module parses that surface and resolves one path to its owners,
//! purely and deterministically (no I/O, no network — the forge's
//! approval state is a later, network-bound step).
//!
//! Supported grammar: `#` comments (whole-line and trailing inline),
//! blank lines, `[section]` headers
//! (ignored), and rule lines carrying a pattern plus one or more owners
//! (`@user`, `@org/team` or an email). Patterns follow the documented
//! gitignore-like shape: a leading `/` anchors to the repo root, a
//! trailing `/` means "everything under this directory", `*` matches
//! within one path segment and `**` crosses segments (the shared
//! [`crate::glob`] grammar), and a pattern with no `/` at all matches a
//! basename at any depth. `!` negation is not part of CODEOWNERS and is
//! refused as an ownerless/invalid rule.

use crate::glob;

/// One CODEOWNERS rule: a path pattern and the owners it assigns.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Rule {
    /// The pattern as written (a leading `/` anchors it to the root).
    pub pattern: String,
    /// The owners (`@user`, `@org/team` or an email), in file order.
    pub owners: Vec<String>,
}

/// Parses a CODEOWNERS document. Fail-closed: a rule line with no owner
/// or with a `!` negation pattern is an error (the gate reports it),
/// because such a line would leave the path's ownership ambiguous.
pub fn parse(text: &str) -> Result<Vec<Rule>, String> {
    let mut rules = Vec::new();
    for (index, line) in text.lines().enumerate() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if line.starts_with('[') && line.ends_with(']') {
            // `[Section]` headers carry no pattern.
            continue;
        }
        let mut parts = line.split_whitespace();
        let Some(pattern) = parts.next() else {
            continue;
        };
        if pattern.starts_with('!') {
            return Err(format!(
                "line {}: `!` negation is not part of the CODEOWNERS grammar",
                index + 1
            ));
        }
        // An inline `#` starts a comment: the owners stop there.
        let owners: Vec<String> = parts
            .take_while(|token| !token.starts_with('#'))
            .map(str::to_owned)
            .collect();
        if owners.is_empty() {
            return Err(format!(
                "line {}: the rule `{pattern}` names no owner",
                index + 1
            ));
        }
        rules.push(Rule {
            pattern: pattern.to_owned(),
            owners,
        });
    }
    Ok(rules)
}

/// The owners that govern `path` — the **last** matching rule wins, as
/// the CODEOWNERS contract states. `None` when no rule matches
/// (unowned).
#[must_use]
pub fn owner_of<'a>(rules: &'a [Rule], path: &str) -> Option<&'a Rule> {
    rules.iter().rev().find(|rule| matches(&rule.pattern, path))
}

/// Whether one CODEOWNERS pattern matches a repo-relative `path`.
fn matches(pattern: &str, path: &str) -> bool {
    let path = path.trim_start_matches("./").trim_start_matches('/');
    if pattern.is_empty() {
        return false;
    }
    if let Some(prefix) = pattern.strip_suffix('/') {
        // A directory pattern governs everything under it; an unanchored
        // one governs every directory of that name.
        let body = prefix.trim_start_matches('/');
        let anchored = prefix.starts_with('/');
        return glob::matches(&format!("{body}/**"), path)
            || (!anchored && glob::matches(&format!("**/{body}/**"), path));
    }
    if let Some(rest) = pattern.strip_prefix('/') {
        // Anchored: the path must match from the root.
        return glob::matches(rest, path);
    }
    if pattern.contains('/') {
        return glob::matches(pattern, path);
    }
    // A bare pattern matches the basename at any depth.
    let basename = path.rsplit('/').next().unwrap_or(path);
    glob::matches(pattern, basename)
}

#[cfg(test)]
mod tests {
    use super::*;

    const DOCUMENT: &str = "# owners\n\n*                @default-owner\n/crates/core/**  @core-team @lead\n*.md             @docs-team\n/docs/           @docs-team\n[Apps]\ncrates/app/      @app-team\n";

    #[test]
    fn the_last_matching_rule_wins() {
        let rules = parse(DOCUMENT).expect("the document parses");
        assert_eq!(
            owner_of(&rules, "crates/core/src/lib.rs").map(|rule| rule.owners.clone()),
            Some(vec!["@core-team".to_owned(), "@lead".to_owned()])
        );
        assert_eq!(
            owner_of(&rules, "README.md").map(|rule| rule.owners.clone()),
            Some(vec!["@docs-team".to_owned()])
        );
        assert_eq!(
            owner_of(&rules, "docs/guide.md").map(|rule| rule.owners.clone()),
            Some(vec!["@docs-team".to_owned()]),
            "the later /docs/ rule beats both * and *.md"
        );
        assert_eq!(
            owner_of(&rules, "crates/app/Cargo.toml").map(|rule| rule.owners.clone()),
            Some(vec!["@app-team".to_owned()])
        );
        assert_eq!(
            owner_of(&rules, "src/main.rs").map(|rule| rule.owners.clone()),
            Some(vec!["@default-owner".to_owned()])
        );
    }

    #[test]
    fn an_empty_document_owns_nothing_and_a_rule_needs_an_owner() {
        assert_eq!(parse("").expect("empty parses").len(), 0);
        assert_eq!(
            owner_of(&parse("* @a\n").expect("parses"), "x"),
            Some(&Rule {
                pattern: "*".to_owned(),
                owners: vec!["@a".to_owned()],
            })
        );
        let error = parse("/crates/**\n").expect_err("an ownerless rule refuses");
        assert!(error.contains("names no owner"), "{error}");
        let error = parse("!/secret\n@a\n").expect_err("negation refuses");
        assert!(error.contains("negation"), "{error}");
    }

    #[test]
    fn an_inline_comment_ends_the_owner_list() {
        let rules = parse("/Cargo.toml @root-team # the release owners\n").expect("parses");
        assert_eq!(
            rules.first().map(|rule| rule.owners.clone()),
            Some(vec!["@root-team".to_owned()]),
            "the comment is not an owner"
        );
        let error = parse("/Cargo.toml # nobody yet\n").expect_err("ownerless refuses");
        assert!(error.contains("names no owner"), "{error}");
    }

    #[test]
    fn comments_sections_and_blank_lines_are_ignored() {
        let rules = parse("\n# c\n[SECTION]\n/one.md @a\n\n").expect("parses");
        assert_eq!(rules.len(), 1);
        assert_eq!(rules.first().map(|r| r.pattern.as_str()), Some("/one.md"));
        assert!(
            owner_of(&rules, "one.md").is_some(),
            "the anchored rule matches the root file"
        );
        assert!(
            owner_of(&rules, "deep/one.md").is_none(),
            "an anchored pattern does not match a nested file"
        );
        let unanchored = parse("docs/ @d\n").expect("parses");
        assert!(owner_of(&unanchored, "docs/a.md").is_some());
        assert!(owner_of(&unanchored, "x/docs/a.md").is_some());
    }
}
