//! The `Dockerfile` grammar (M8 ADR-0063), hand-rolled over the VERIFIED
//! reference (`docs/research/docker-image-tags.md`, from
//! `docs.docker.com/reference/dockerfile/` and the OCI Image Spec's
//! annotations table):
//!
//! - the format: *"# Comment INSTRUCTION arguments"* — *"The instruction
//!   is not case-sensitive. However, convention is for them to be
//!   UPPERCASE"* — and *"Comment lines are removed before the Dockerfile
//!   instructions are executed"*;
//! - the LABEL instruction: *"The LABEL instruction adds metadata to an
//!   image. A LABEL is a key-value pair"* with the syntax
//!   `LABEL <key>=<value> [<key>=<value>...]` — *"An image can have more
//!   than one label. You can specify multiple labels on a single
//!   line"* (the reference's own examples carry spaces around `=` and
//!   quoted keys: `LABEL "com.example.vendor" = "ACME Incorporated"`);
//! - values: *"To include spaces within a LABEL value, use quotes and
//!   backslashes as you would in command-line parsing"* and *"Be sure to
//!   use double quotes and not single quotes"*;
//! - the override rule: *"If a label already exists but with a different
//!   value, the most-recently-applied value overrides any
//!   previously-set value"* — the LAST version label is the row's site;
//! - `FROM`: *"The FROM instruction initializes a new build stage and
//!   sets the base image"* — its tag is the base image's version, never
//!   this package's (consumed unmodeled; not a version site);
//! - the version annotation: `org.opencontainers.image.version` —
//!   *"version of the packaged software"*, *"version MAY be Semantic
//!   versioning-compatible"* (the OCI Image Spec's annotations table).
//!
//! The scanner is offset-preserving like the sibling hand-written
//! lexers (ADR-0001's JSON scanner, ADR-0057's go.mod lexer, ADR-0061's
//! gemspec lexer): spans point into the ORIGINAL bytes — a value carried
//! over a line continuation keeps the byte offsets of the file it lives
//! in (invariant I4). Escaped characters inside quoted values ride
//! verbatim (a value the plan contract's semver cannot parse is never
//! rewritten).

use halyard_core::package::Span;

/// Parse error with the offending 1-based physical line.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DockerfileError {
    /// 1-based line the error was detected on.
    pub line: usize,
    /// What went wrong.
    pub message: String,
}

impl std::fmt::Display for DockerfileError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "invalid Dockerfile at line {}: {}",
            self.line, self.message
        )
    }
}

impl std::error::Error for DockerfileError {}

/// One parsed `LABEL` pair: the key, the value's text (the quoted
/// value's inner bytes or the bare token) and the value's absolute
/// byte span in the original content.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LabelPair {
    /// The label key (`org.opencontainers.image.version`).
    pub key: String,
    /// The value's text (the inner bytes of a quoted value, the bare
    /// token otherwise), resolved through a same-stage `ARG` default
    /// when the value is an exact `$NAME` / `${NAME}` reference.
    pub value: String,
    /// Absolute span of the value's inner bytes.
    pub span: Span,
    /// When the value is an exact `$NAME` / `${NAME}` reference resolved
    /// to a same-stage `ARG` default, the default's value span — the
    /// truthful edit site (rewriting the `ARG` default keeps the
    /// reference intact).
    pub arg_site: Option<Span>,
}

/// One parsed `Dockerfile` (the planning-relevant subset).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Dockerfile {
    /// Every `LABEL` pair in the final image, in document order across
    /// all `LABEL` instructions (the Dockerfile reference's documented
    /// multi-pair form included, and the stage-reachability rule:
    /// *"labels from intermediate stages are only present in the final
    /// image if the final stage is directly or indirectly based on
    /// them"*). Empty for a Dockerfile without metadata rows.
    pub labels: Vec<LabelPair>,
    /// Labels carried by stages that do not reach the final image (the
    /// stage-reachability rule drops them; the adapter warns).
    pub unreachable_labels: Vec<LabelPair>,
    /// The number of `FROM` instructions (multi-stage builds included —
    /// the reference's *"FROM can appear multiple times within a single
    /// Dockerfile"*). Consumed unmodeled: a `FROM` row's tag is the
    /// base image's version, never this package's.
    pub from_rows: usize,
}

/// One build stage: its `FROM` base (an image or a prior stage name)
/// and its optional `AS` name.
#[derive(Clone, Debug, Default)]
struct Stage {
    base: String,
    name: Option<String>,
}

/// The parser's running state: stages, the current stage's `ARG`
/// defaults (name → optional default value with its span), the globally
/// scoped `ARG` defaults, and every label with its stage index.
#[derive(Clone, Debug, Default)]
struct ParseState {
    stages: Vec<Stage>,
    current: Option<usize>,
    globals: Vec<(String, Option<LabelValue>)>,
    stage_args: Vec<Vec<(String, Option<LabelValue>)>>,
    labels: Vec<(Option<usize>, LabelPair)>,
    from_rows: usize,
}

/// One byte of the flattened logical line: its original-file offset and
/// the byte itself. The space a joined continuation contributes carries
/// [`NO_ORIGIN`]; it can never sit inside a captured span (a canonical
/// semver value cannot span a continuation).
type FlatByte = (usize, u8);

/// The sentinel original offset of a joiner-contributed byte.
const NO_ORIGIN: usize = usize::MAX;

/// Parses the planning-relevant subset of `text` at the VERIFIED
/// grammar: comment lines and line continuations follow the documented
/// format rules, `LABEL` pairs are captured with their value spans,
/// `FROM` rows are counted and otherwise consumed.
pub fn parse_dockerfile(text: &str) -> Result<Dockerfile, DockerfileError> {
    let mut parser = ParseState::default();
    let bytes = text.as_bytes();
    let mut at = 0usize;
    let mut next_line_no = 1usize;
    while at < bytes.len() {
        // One physical line (the comment rule: "Comment lines are
        // removed before the Dockerfile instructions are executed").
        let line_start = at;
        let mut line_end = at;
        while line_end < bytes.len() && bytes.get(line_end) != Some(&b'\n') {
            line_end += 1;
        }
        let raw = text.get(line_start..line_end).unwrap_or_default();
        let line_no = next_line_no;
        next_line_no += 1;
        at = if line_end < bytes.len() {
            line_end + 1
        } else {
            line_end
        };
        let trimmed = raw.trim_start();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        // Flatten the logical line (continuations joined, the
        // documented format's trailing-`\` rule) while keeping every
        // carried byte's original offset.
        let mut flat: Vec<FlatByte> = Vec::new();
        let mut segment = raw;
        let mut segment_start = line_start;
        let mut last_line_no = line_no;
        loop {
            let trimmed_end = segment.trim_end();
            let continues = trimmed_end.ends_with('\\');
            let carried = if continues {
                trimmed_end.strip_suffix('\\').unwrap_or(trimmed_end)
            } else {
                segment
            };
            let carried_start = segment_start + offset_in(segment, carried);
            for (index, byte) in carried.as_bytes().iter().enumerate() {
                flat.push((carried_start + index, *byte));
            }
            if !continues {
                break;
            }
            if at >= bytes.len() {
                return Err(DockerfileError {
                    line: last_line_no,
                    message: "the line continuation runs past the end of the file".to_owned(),
                });
            }
            let continuation_start = at;
            let mut continuation_end = at;
            while continuation_end < bytes.len() && bytes.get(continuation_end) != Some(&b'\n') {
                continuation_end += 1;
            }
            let next_segment = text
                .get(continuation_start..continuation_end)
                .unwrap_or_default();
            let leading = next_segment.len() - next_segment.trim_start().len();
            at = if continuation_end < bytes.len() {
                continuation_end + 1
            } else {
                continuation_end
            };
            last_line_no += 1;
            next_line_no = last_line_no + 1;
            flat.push((NO_ORIGIN, b' '));
            segment = next_segment.trim_start();
            segment_start = continuation_start + leading;
        }
        parse_instruction(&flat, line_no, &mut parser)?;
    }
    Ok(finish(parser))
}

/// Assembles the parsed [`Dockerfile`]: reachability filters the labels
/// into the final image's set and the dropped set.
fn finish(parser: ParseState) -> Dockerfile {
    let mut out = Dockerfile {
        labels: Vec::new(),
        unreachable_labels: Vec::new(),
        from_rows: parser.from_rows,
    };
    // The stage-reachability rule: the final stage plus every stage it
    // is directly or indirectly based on (`FROM <stage>`) carries its
    // labels into the final image; any other stage's labels are
    // dropped and surfaced for the adapter's warning.
    let count = parser.stages.len();
    let mut reachable = vec![false; count];
    if count > 0 {
        for index in stage_chain(&parser, count - 1) {
            if let Some(slot) = reachable.get_mut(index) {
                *slot = true;
            }
        }
    }
    for (stage, pair) in parser.labels {
        match stage {
            Some(index) if !reachable.get(index).copied().unwrap_or(true) => {
                out.unreachable_labels.push(pair);
            }
            _ => out.labels.push(pair),
        }
    }
    out
}

/// The byte offset of `needle` inside `whole` (both borrowed from the
/// same allocation).
fn offset_in(whole: &str, needle: &str) -> usize {
    needle.as_ptr() as usize - whole.as_ptr() as usize
}

/// Parses one logical instruction line (the flattened byte vector): the
/// instruction word (not case-sensitive — the documented format), then
/// the `FROM`, `ARG` and `LABEL` rows the planning subset models.
fn parse_instruction(
    flat: &[FlatByte],
    line: usize,
    parser: &mut ParseState,
) -> Result<(), DockerfileError> {
    let word_end = flat
        .iter()
        .position(|(_, byte)| byte.is_ascii_whitespace())
        .unwrap_or(flat.len());
    let word: Vec<u8> = flat
        .get(..word_end)
        .unwrap_or_default()
        .iter()
        .map(|&(_, byte)| byte)
        .collect();
    let instruction = String::from_utf8_lossy(&word).to_string();
    let mut cursor = word_end;
    skip_whitespace(flat, &mut cursor);
    if instruction.eq_ignore_ascii_case("FROM") {
        parser.from_rows += 1;
        let tokens = line_tokens(flat, &mut cursor);
        let mut iter = tokens.iter().skip_while(|token| token.starts_with("--"));
        let base = iter.next().cloned().unwrap_or_default();
        let mut name = None;
        if let Some(token) = iter.next()
            && token.eq_ignore_ascii_case("AS")
        {
            name = iter.next().cloned();
        }
        parser.stages.push(Stage { base, name });
        parser.stage_args.push(Vec::new());
        parser.current = Some(parser.stages.len().saturating_sub(1));
        return Ok(());
    }
    if instruction.eq_ignore_ascii_case("ARG") {
        parse_arg_row(flat, &mut cursor, line, parser)?;
        return Ok(());
    }
    if !instruction.eq_ignore_ascii_case("LABEL") {
        // Every other instruction is consumed unmodeled.
        return Ok(());
    }
    parse_label_row(flat, &mut cursor, line, parser)
}

/// Parses one `LABEL` row (`LABEL <key>=<value> …`): every pair carries
/// its value span, resolved through a same-stage `ARG` default when the
/// value is an exact `$NAME` / `${NAME}` reference.
fn parse_label_row(
    flat: &[FlatByte],
    cursor: &mut usize,
    line: usize,
    state: &mut ParseState,
) -> Result<(), DockerfileError> {
    while *cursor < flat.len() {
        let key = parse_token(flat, cursor, line)?;
        if key.is_empty() {
            return Err(DockerfileError {
                line,
                message: "the LABEL pair carries no key".to_owned(),
            });
        }
        skip_whitespace(flat, cursor);
        match flat.get(*cursor).map(|&(_, byte)| byte) {
            Some(b'=') => *cursor += 1,
            _ => {
                return Err(DockerfileError {
                    line,
                    message: format!("the LABEL pair for {key:?} carries no `=` separator"),
                });
            }
        }
        skip_whitespace(flat, cursor);
        let value = parse_value(flat, cursor, line)?;
        let mut resolved = value.clone();
        let mut arg_site = None;
        if let Some(name) = exact_variable_ref(&value.text)
            && let Some(Some(default)) = lookup_arg(state, &name)
            && !default.text.contains('$')
        {
            resolved = default.clone();
            arg_site = Some(default.span);
        }
        state.labels.push((
            state.current,
            LabelPair {
                key,
                value: resolved.text,
                span: value.span,
                arg_site,
            },
        ));
        skip_whitespace(flat, cursor);
    }
    Ok(())
}

/// Reads the whitespace-separated tokens of one line from `*cursor`
/// (whitespace-delimited, so a `--platform=linux/amd64` flag stays one
/// token instead of splitting at `=`).
fn line_tokens(flat: &[FlatByte], cursor: &mut usize) -> Vec<String> {
    let mut tokens = Vec::new();
    while *cursor < flat.len() {
        let start = *cursor;
        while flat
            .get(*cursor)
            .is_some_and(|&(_, byte)| !byte.is_ascii_whitespace())
        {
            *cursor += 1;
        }
        tokens.push(flat_text(flat, start, *cursor));
        skip_whitespace(flat, cursor);
    }
    tokens
}

/// Parses one `ARG` row (`ARG <name>[=<default value>] …`): a value-less
/// redeclaration inside a stage inherits the globally declared default
/// (the reference's *"To use the default value of an `ARG` declared
/// before the first `FROM` use an `ARG` instruction without a value
/// inside of a build stage"*).
fn parse_arg_row(
    flat: &[FlatByte],
    cursor: &mut usize,
    line: usize,
    state: &mut ParseState,
) -> Result<(), DockerfileError> {
    while *cursor < flat.len() {
        let name = parse_token(flat, cursor, line)?;
        if name.is_empty() {
            return Err(DockerfileError {
                line,
                message: "the ARG row carries no name".to_owned(),
            });
        }
        skip_whitespace(flat, cursor);
        let value = if flat.get(*cursor).map(|&(_, byte)| byte) == Some(b'=') {
            *cursor += 1;
            skip_whitespace(flat, cursor);
            // An ARG default the span scanner cannot represent (an
            // empty default, a value spanning a continuation) is
            // consumed as "no default" rather than failing the whole
            // manifest — the label stays unresolved and non-canonical.
            if let Ok(value) = parse_value(flat, cursor, line) {
                Some(value)
            } else {
                *cursor = flat.len();
                None
            }
        } else {
            None
        };
        match state.current {
            Some(index) => {
                let value = value.or_else(|| inherited_default(state, &name));
                if let Some(slot) = state.stage_args.get_mut(index) {
                    slot.push((name, value));
                }
            }
            None => state.globals.push((name, value)),
        }
        skip_whitespace(flat, cursor);
    }
    Ok(())
}

/// The name of an exact `$NAME` / `${NAME}` variable reference (the
/// documented *"notated in the Dockerfile either with `$variable_name`
/// or `${variable_name}`"* form), `None` for anything else.
fn exact_variable_ref(value: &str) -> Option<String> {
    let name = value
        .strip_prefix("${")
        .and_then(|rest| rest.strip_suffix('}'))
        .or_else(|| value.strip_prefix('$'))?;
    let valid = !name.is_empty()
        && name
            .chars()
            .next()
            .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
        && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
    valid.then(|| name.to_owned())
}

/// The default a value-less `ARG` redeclaration inherits: the nearest
/// literal default in the current stage's chain, then the global
/// `ARG` defaults.
fn inherited_default(state: &ParseState, name: &str) -> Option<LabelValue> {
    if let Some(current) = state.current {
        for index in stage_chain(state, current) {
            let scope: &[(String, Option<LabelValue>)] =
                state.stage_args.get(index).map_or(&[], Vec::as_slice);
            if let Some(found) = scope
                .iter()
                .rev()
                .find(|(key, value)| key == name && value.is_some())
                .and_then(|(_, value)| value.clone())
            {
                return Some(found);
            }
        }
    }
    state
        .globals
        .iter()
        .rev()
        .find(|(key, _)| key == name)
        .and_then(|(_, value)| value.clone())
}

/// Looks `name` up in the current stage's `ARG` scope: the stage's own
/// declarations (last wins), then the stages it is based on along the
/// `FROM <stage>` chain (the reference's *"An `ARG` variable declared
/// within a build stage is automatically inherited by other stages
/// based on that stage"*). An unrelated stage's args are out of scope.
fn lookup_arg<'a>(state: &'a ParseState, name: &str) -> Option<&'a Option<LabelValue>> {
    let Some(current) = state.current else {
        return state
            .globals
            .iter()
            .rev()
            .find(|(key, _)| key == name)
            .map(|(_, value)| value);
    };
    for index in stage_chain(state, current) {
        let scope: &[(String, Option<LabelValue>)] =
            state.stage_args.get(index).map_or(&[], Vec::as_slice);
        if let Some(found) = scope.iter().rev().find(|(key, _)| key == name) {
            return Some(&found.1);
        }
    }
    None
}

/// The stage chain a stage belongs to: the stage itself, then the stage
/// its `FROM` names, and so on (stage names match ASCII
/// case-insensitively). Bounded by the stage count, so a malformed
/// cycle cannot loop forever.
fn stage_chain(state: &ParseState, origin: usize) -> Vec<usize> {
    let mut chain = Vec::new();
    let mut current = Some(origin);
    while let Some(index) = current {
        if chain.contains(&index) || chain.len() > state.stages.len() {
            break;
        }
        chain.push(index);
        let base = state.stages.get(index).map(|stage| stage.base.as_str());
        current = base.and_then(|base| {
            (0..index).rev().find(|&prior| {
                state
                    .stages
                    .get(prior)
                    .and_then(|stage| stage.name.as_deref())
                    .is_some_and(|name| name.eq_ignore_ascii_case(base))
            })
        });
    }
    chain
}

/// Advances `*cursor` past ASCII whitespace.
fn skip_whitespace(flat: &[FlatByte], cursor: &mut usize) {
    while flat
        .get(*cursor)
        .is_some_and(|&(_, byte)| byte.is_ascii_whitespace())
    {
        *cursor += 1;
    }
}

/// The value shape: the inner text plus the absolute span.
#[derive(Clone, Debug)]
struct LabelValue {
    text: String,
    span: Span,
}

/// Consumes one key token (bare to whitespace/`=` or double-quoted —
/// the reference's `LABEL "com.example.vendor" = "ACME Incorporated"`
/// form) starting at `*cursor`, advancing it.
fn parse_token(
    flat: &[FlatByte],
    cursor: &mut usize,
    line: usize,
) -> Result<String, DockerfileError> {
    if flat.get(*cursor).is_some_and(|&(_, byte)| byte == b'"') {
        return Ok(parse_quoted(flat, cursor, line)?.text);
    }
    let start = *cursor;
    while flat
        .get(*cursor)
        .is_some_and(|&(_, byte)| !byte.is_ascii_whitespace() && byte != b'=')
    {
        *cursor += 1;
    }
    Ok(flat_text(flat, start, *cursor))
}

/// Consumes one `value` token starting at `*cursor`: a double-quoted
/// literal (the documented *"use quotes … as you would in command-line
/// parsing"* form; *"Be sure to use double quotes"*) or a bare token to
/// the next whitespace. The span covers the value's inner bytes in the
/// ORIGINAL coordinates.
fn parse_value(
    flat: &[FlatByte],
    cursor: &mut usize,
    line: usize,
) -> Result<LabelValue, DockerfileError> {
    if flat.get(*cursor).is_some_and(|&(_, byte)| byte == b'"') {
        return parse_quoted(flat, cursor, line);
    }
    // A bare token: to the next whitespace. Backslash escapes join the
    // token (the command-line parsing posture; a canonical semver value
    // carries none).
    let start = *cursor;
    while let Some(&(offset, byte)) = flat.get(*cursor) {
        if byte == b'\\' && *cursor + 1 < flat.len() {
            *cursor += 2;
            let _ = offset;
            continue;
        }
        if byte.is_ascii_whitespace() {
            break;
        }
        *cursor += 1;
    }
    let span = span_of(flat, start, *cursor, line)?;
    Ok(LabelValue {
        text: flat_text(flat, start, *cursor),
        span,
    })
}

/// Consumes a double-quoted literal starting at `*cursor` (the opening
/// quote included), advancing past the closing quote. Returns the inner
/// text and its absolute span; escapes ride verbatim.
fn parse_quoted(
    flat: &[FlatByte],
    cursor: &mut usize,
    line: usize,
) -> Result<LabelValue, DockerfileError> {
    let open = *cursor;
    let mut at = open.saturating_add(1);
    while let Some(&(_, byte)) = flat.get(at) {
        match byte {
            b'\\' => at = at.saturating_add(2),
            b'"' => {
                let text = flat_text(flat, open.saturating_add(1), at);
                let span = span_of(flat, open.saturating_add(1), at, line)?;
                *cursor = at.saturating_add(1);
                return Ok(LabelValue { text, span });
            }
            _ => at += 1,
        }
    }
    Err(DockerfileError {
        line,
        message: "the quoted value carries no closing quote".to_owned(),
    })
}

/// The text of `flat[start..end]`.
fn flat_text(flat: &[FlatByte], start: usize, end: usize) -> String {
    let bytes: Vec<u8> = flat
        .get(start..end)
        .unwrap_or_default()
        .iter()
        .map(|&(_, byte)| byte)
        .collect();
    String::from_utf8_lossy(&bytes).to_string()
}

/// Builds a span from the flattened line's original offsets, refusing
/// boundaries that fall outside the line, on joiner-contributed bytes
/// (a value spanning a continuation would not survive an in-place edit
/// byte-untouched) or past the plan contract's coordinate range.
fn span_of(
    flat: &[FlatByte],
    start: usize,
    end: usize,
    line: usize,
) -> Result<Span, DockerfileError> {
    let map = |index: usize, what: &str| -> Result<u32, DockerfileError> {
        let offset = flat
            .get(index)
            .map(|&(offset, _)| offset)
            .ok_or_else(|| DockerfileError {
                line,
                message: format!("the {what} boundary falls outside the line"),
            })?;
        if offset == NO_ORIGIN {
            return Err(DockerfileError {
                line,
                message: format!(
                    "the {what} spans a line continuation — the value's bytes would not \
                     survive an in-place edit untouched"
                ),
            });
        }
        u32::try_from(offset).map_err(|_| DockerfileError {
            line,
            message: "the value span exceeds the plan contract's coordinate range".to_owned(),
        })
    };
    // A bare token running to the end of the line ends one byte past
    // the last byte's original offset (the closing boundary has no
    // byte of its own).
    let end_offset = if end == flat.len() {
        let last = flat
            .last()
            .map(|&(offset, _)| offset)
            .ok_or_else(|| DockerfileError {
                line,
                message: "the value end boundary falls outside the line".to_owned(),
            })?;
        if last == NO_ORIGIN {
            return Err(DockerfileError {
                line,
                message: "the value end spans a line continuation — the value's bytes would \
                          not survive an in-place edit untouched"
                    .to_owned(),
            });
        }
        let offset = u32::try_from(last).map_err(|_| DockerfileError {
            line,
            message: "the value span exceeds the plan contract's coordinate range".to_owned(),
        })?;
        offset.checked_add(1).ok_or_else(|| DockerfileError {
            line,
            message: "the value span exceeds the plan contract's coordinate range".to_owned(),
        })?
    } else {
        map(end, "value end")?
    };
    Ok(Span {
        start: map(start, "value start")?,
        end: end_offset,
    })
}
