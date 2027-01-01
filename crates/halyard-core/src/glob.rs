//! Member-glob matching (§6.2): one deterministic matcher shared by the
//! Cargo and npm adapters so both ecosystems expand member patterns the
//! same way (invariant I3).
//!
//! Supported syntax (superset of what Cargo `members` / pnpm `packages`
//! globs use in practice):
//!
//! * `*` — any run of characters **not** containing `/`;
//! * `**` — a whole path segment matching any number of segments,
//!   including zero (`a/**/b` matches `a/b`);
//! * `?` — exactly one character, not `/`;
//! * `[abc]`, `[a-z]`, `[!a-z]` — character classes (negated with `!`);
//! * a trailing `/` means "everything under this prefix" (`prefix/**`).
//!
//! Patterns are matched against **directories** derived from the committed
//! file list (a workspace member is a directory containing a manifest);
//! `match_segment` is the single-segment `fnmatch`-style matcher and
//! `matches` the whole-path entry point. Matching is pure, allocation
//! light and total: no input panics.

/// True when `path` (forward-slash separated) matches `pattern`.
pub fn matches(pattern: &str, path: &str) -> bool {
    // A trailing `/` in the pattern targets everything under the prefix.
    let (pattern, path) = if pattern.ends_with('/') {
        let stripped = pattern.strip_suffix('/').unwrap_or(pattern);
        let prefixed = format!("{stripped}/**");
        let path = path.strip_suffix('/').unwrap_or(path);
        (prefixed, path.to_owned())
    } else {
        (pattern.to_owned(), path.to_owned())
    };
    let pattern_parts: Vec<&str> = pattern.split('/').collect();
    let path_parts: Vec<&str> = path.split('/').collect();
    match_segments(&pattern_parts, &path_parts)
}

/// Whole-name glob matching (`fnmatch` without `FNM_PATHNAME`: `*`
/// crosses `/`, so `*` matches a scoped name like `@scope/name`).
/// This is the policy selector matcher: a package name is one name, not
/// a path.
pub fn matches_name(pattern: &str, name: &str) -> bool {
    let pat: Vec<char> = pattern.chars().collect();
    let name: Vec<char> = name.chars().collect();
    seg_match(&pat, &name)
}

/// Glob matcher over one path segment (`fnmatch` semantics, UTF-8
/// aware) — the private leaf under [`matches`]; the segment matcher the
/// backtracking walker ([`match_segments`]) recurses through.
fn match_segment(pattern: &str, segment: &str) -> bool {
    let pat: Vec<char> = pattern.chars().collect();
    let seg: Vec<char> = segment.chars().collect();
    seg_match(&pat, &seg)
}

/// Segment matcher over pattern/path char slices: bottom-up DP over
/// `(pattern char, segment char)` indices. `table[i * (m + 1) + j]` is
/// true when `pat[i..]` matches `seg[j..]`; a `*` consumes zero segment
/// characters (advance the pattern) or one more (stay on the star), so the
/// table is filled in reverse and the walk is linear in `pat.len() ×
/// seg.len()` on every input — no backtracking, no unbounded retry.
fn seg_match(pat: &[char], seg: &[char]) -> bool {
    let n = pat.len();
    let m = seg.len();
    let row = m + 1;
    let mut table = vec![false; (n + 1) * row];
    for i in (0..=n).rev() {
        for j in (0..=m).rev() {
            let ok = match pat.get(i).copied() {
                Some('*') => {
                    let zero = table.get((i + 1) * row + j).copied().unwrap_or(false);
                    let one = j < m && table.get(i * row + (j + 1)).copied().unwrap_or(false);
                    zero || one
                }
                Some('?') => j < m && table.get((i + 1) * row + (j + 1)).copied().unwrap_or(false),
                Some('[') => match class_end(pat, i) {
                    Some(end) => {
                        let body = pat.get(i + 1..end).unwrap_or(&[]);
                        seg.get(j).is_some_and(|c| class_matches(body, *c))
                            && table
                                .get((end + 1) * row + (j + 1))
                                .copied()
                                .unwrap_or(false)
                    }
                    // Unterminated class: `[` is a literal.
                    None => {
                        seg.get(j) == Some(&'[')
                            && table.get((i + 1) * row + (j + 1)).copied().unwrap_or(false)
                    }
                },
                Some(pc) => {
                    seg.get(j) == Some(&pc)
                        && table.get((i + 1) * row + (j + 1)).copied().unwrap_or(false)
                }
                None => j == m,
            };
            if let Some(cell) = table.get_mut(i * row + j) {
                *cell = ok;
            }
        }
    }
    table.first().copied().unwrap_or(false)
}

/// Finds the `]` closing a class opened at `open` (index of `[`); returns
/// the index of `]`. Handles `[!`/`[^` prefixes and single `]` literals
/// right after the opening (`[]]`).
fn class_end(pat: &[char], open: usize) -> Option<usize> {
    let mut rest = pat.get(open + 1..)?;
    let mut base = open + 1;
    if matches!(rest.first(), Some('!' | '^')) {
        rest = rest.get(1..).unwrap_or(&[]);
        base += 1;
    }
    if rest.first() == Some(&']') {
        rest = rest.get(1..).unwrap_or(&[]); // first `]` is a literal member
        base += 1;
    }
    let close = rest.iter().position(|&c| c == ']')?;
    Some(base + close)
}

/// Evaluates the class body (`a-z`, `!abc`, …) against one char.
fn class_matches(body: &[char], c: char) -> bool {
    let (negated, mut rest) = match body.first() {
        Some('!' | '^') => (true, body.get(1..).unwrap_or(&[])),
        _ => (false, body),
    };
    let mut hit = false;
    while let Some(first) = rest.first().copied() {
        let dash = rest.get(1).copied();
        let last = rest.get(2).copied();
        if dash == Some('-')
            && let Some(b) = last
        {
            if (first..=b).contains(&c) {
                hit = true;
            }
            rest = rest.get(3..).unwrap_or(&[]);
        } else {
            if first == c {
                hit = true;
            }
            rest = rest.get(1..).unwrap_or(&[]);
        }
    }
    hit != negated
}

/// Whole-pattern matcher over segment lists supporting `**`. Bottom-up
/// DP over `(pattern segment, path segment)` indices: polynomial time and
/// total on every input (nested `**` cannot blow up — the naive per-take
/// recursion was exponential there).
fn match_segments(pattern_parts: &[&str], path_parts: &[&str]) -> bool {
    let pattern_len = pattern_parts.len();
    let path_len = path_parts.len();
    // `table[i * (path_len + 1) + j]` =
    // pattern_parts[i..] matches path_parts[j..].
    let mut table = vec![false; (pattern_len + 1) * (path_len + 1)];
    // Both exhausted: match.
    if let Some(cell) = table.get_mut(pattern_len * (path_len + 1) + path_len) {
        *cell = true;
    }
    for i in (0..pattern_len).rev() {
        for j in (0..=path_len).rev() {
            let pattern = pattern_parts.get(i).unwrap_or(&"");
            // Two or more consecutive stars in one segment act as `**`
            // (fnmatch/gitignore convention: `***` ≡ `**`); a single `*`
            // stays within its segment.
            let multi_star = pattern.len() >= 2 && pattern.chars().all(|c| c == '*');
            let ok = if multi_star {
                // `**` consumes zero path segments…
                let consume_zero = table
                    .get((i + 1) * (path_len + 1) + j)
                    .copied()
                    .unwrap_or(false);
                // …or one (including the last, so it can also swallow a
                // trailing empty segment produced by a trailing `/`).
                let consume_one = j < path_len
                    && table
                        .get(i * (path_len + 1) + (j + 1))
                        .copied()
                        .unwrap_or(false);
                consume_zero || consume_one
            } else {
                let segment = path_parts.get(j);
                match segment {
                    Some(seg) => {
                        match_segment(pattern, seg)
                            && table
                                .get((i + 1) * (path_len + 1) + (j + 1))
                                .copied()
                                .unwrap_or(false)
                    }
                    None => false,
                }
            };
            if let Some(cell) = table.get_mut(i * (path_len + 1) + j) {
                *cell = ok;
            }
        }
    }
    table.first().copied().unwrap_or(false)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn literal_and_single_star() {
        assert!(matches("crates/core", "crates/core"));
        assert!(!matches("crates/core", "crates/other"));
        assert!(matches("crates/*", "crates/core"));
        assert!(matches("crates/*", "crates/a-b"));
        // `*` does not cross separators.
        assert!(!matches("crates/*", "crates/a/b"));
        assert!(!matches("crates/*", "crates"));
    }

    #[test]
    fn double_star_semantics() {
        assert!(matches("crates/**", "crates/a/b/c"));
        assert!(matches("crates/**", "crates/core"));
        // `**` may match zero segments.
        assert!(matches("a/**/b", "a/b"));
        assert!(matches("a/**/b", "a/x/y/b"));
        assert!(!matches("a/**/b", "a/x/b/c"));
        assert!(matches("**/core", "a/b/core"));
        assert!(matches("**/core", "core"));
    }

    #[test]
    fn question_and_classes() {
        assert!(matches("crates/???", "crates/abc"));
        assert!(!matches("crates/???", "crates/ab"));
        assert!(!matches("crates/?", "crates/ab"));
        assert!(matches("[abc]*", "apple"));
        assert!(!matches("[abc]*", "date"));
        assert!(matches("[a-f][0-9]", "b7"));
        assert!(!matches("[!a-f]x", "ax"));
        assert!(matches("[!a-f]x", "gx"));
        assert!(matches("arr[]]ow", "arr]ow"));
        assert!(matches("a.b", "a.b"));
        // `.` is literal, not regex meta.
        assert!(!matches("a.b", "axb"));
    }

    #[test]
    fn trailing_slash_prefix() {
        assert!(matches("packages/", "packages/a/b"));
        assert!(matches("packages/", "packages/a"));
        assert!(!matches("packages/", "other/a"));
    }

    #[test]
    fn total_on_arbitrary_input() {
        proptest::proptest!(|(pat in ".*{0,12}", path in "ab/.*{0,12}")| {
            let _ = matches(&pat, &path);
        });
    }

    #[test]
    fn star_is_greedy_but_backtracks() {
        assert!(matches("a*a*a", "aXXaXXa"));
        assert!(matches("*a*b*a*", "bXaYbZaW"));
        assert!(!matches("a*a*a", "aXXaXXb"));
        assert!(matches("***", "anything/at/all"));
        assert!(matches("?", "?"));
    }

    #[test]
    fn a_star_never_matches_past_the_segment_end() {
        // Two stars each need their own literal: one segment cannot feed both.
        assert!(!matches("*a*a", "a"));
        assert!(!matches("??a", "a"));
        assert!(!matches("*?a*", "a"));
        assert!(!matches("**/a/**/a", "a"));
        assert!(matches("*a*a", "aXa"));
        assert!(matches("??a", "xya"));
    }

    #[test]
    fn an_unterminated_class_is_a_literal_bracket() {
        assert!(matches("a[b", "a[b"));
        assert!(matches("[", "["));
        assert!(!matches("a[b", "ab"));
        assert!(!matches("a[b", "aXb"));
    }
}
