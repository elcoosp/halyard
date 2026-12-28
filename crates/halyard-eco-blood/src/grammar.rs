//! The Blood manifest grammar (M8 ADR-0064): the block-literal subset of
//! `package.blood` and `workspace.blood`, hand-rolled over a small lexer
//! (no parser dependency).
//!
//! The VERIFIED grammar lives in `docs/research/blood-manifests.md`
//! (`blood guide packages` on toolchain 0.0.25 plus the real
//! repositories): a manifest is one `Package { ... }` or
//! `Workspace { ... }` block whose fields are `ident: value` rows,
//! optionally comma-separated. Values are string literals, identifiers,
//! numbers, path literals (`.Blood`, `.Git { ... }`, `.Path { ... }`),
//! struct literals (`Dep { ... }`), and bracketed lists.
//!
//! The adapter consumes the fields that shape versioning and the
//! dependency graph — `name`, `version`, `toolchain`, `deps`,
//! `test_deps` (package) and `members`, `toolchain` (workspace) — and
//! skips every other field (`caps`, `test_caps`, `grants`, `batches`,
//! `entry`, `trust`, `src`, `unloaded`, `windows`, `default`, …) by
//! balanced scanning, so the parser never refuses a manifest the
//! compiler accepts for a field it does not model.
//!
//! Comments are `//` / `///` line comments only; `/* ... */` is refused
//! by the language (`SKILL.md` pitfall list) and therefore here too.

use std::fmt;

/// A manifest grammar failure: the human message and the byte offset in
/// the manifest where it was detected.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ParseError {
    /// What is wrong.
    pub message: String,
    /// Byte offset of the offending token (0 when the file is empty).
    pub offset: usize,
}

impl ParseError {
    fn new(message: impl Into<String>, offset: usize) -> Self {
        Self {
            message: message.into(),
            offset,
        }
    }
}

impl fmt::Display for ParseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} (at byte {})", self.message, self.offset)
    }
}

impl std::error::Error for ParseError {}

/// One parsed `package.blood` manifest (the fields the adapter models).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Package {
    /// The package name (`name: "..."`), required by the language.
    pub name: Option<String>,
    /// The optional `version:` row — parsed for diagnostics only; the
    /// tag is the version truth (ADR-0064).
    pub version: Option<String>,
    /// `deps` rows (`DepKind::Normal`).
    pub deps: Vec<Dep>,
    /// `test_deps` rows (`DepKind::Dev`).
    pub test_deps: Vec<Dep>,
    /// The standalone toolchain pin (`toolchain: "X.Y.Z"`).
    pub toolchain: Option<String>,
    /// The default `entry` program name.
    pub entry: Option<String>,
}

/// One parsed `workspace.blood` manifest.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Workspace {
    /// `members: [...]` — directory names/globs (`.` = the root).
    pub members: Vec<String>,
    /// The workspace toolchain pin (`toolchain: "X.Y.Z"`).
    pub toolchain: Option<String>,
}

/// One `Dep { ... }` row.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Dep {
    /// The dependency name.
    pub name: String,
    /// Byte span of the `name` string token (including its quotes).
    pub name_span: (u32, u32),
    /// Where the dependency comes from.
    pub source: DepSource,
}

/// A dependency's `source` field (`None` = no source row at all: the
/// compiler finds a workspace member by name).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DepSource {
    /// No `source:` row: the dependency is looked up among the workspace
    /// members by name.
    ByName,
    /// `.Blood`: one of the compiler's own packages (external).
    Blood,
    /// `.Path { path: "..." }`: a workspace folder relative to the
    /// package.
    Path(String),
    /// `.Git { url, tag | branch | rev, path? }`: an external git pin.
    Git(GitPin),
}

/// A `.Git { ... }` dependency source.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GitPin {
    /// Repository URL.
    pub url: String,
    /// The pinned tag, when the source names one.
    pub tag: Option<String>,
    /// The pinned branch, when the source names one.
    pub branch: Option<String>,
    /// The pinned revision (tag, branch or 40-hex commit), when the
    /// source names one.
    pub rev: Option<String>,
    /// The subfolder inside the repository, when the source names one.
    pub path: Option<String>,
}

impl GitPin {
    /// The pin text as written (`tag`/`branch`/`rev`, else the URL) —
    /// the raw requirement text the plan carries verbatim.
    #[must_use]
    pub fn pin_text(&self) -> String {
        self.tag
            .clone()
            .or_else(|| self.branch.clone())
            .or_else(|| self.rev.clone())
            .unwrap_or_else(|| self.url.clone())
    }
}

impl Dep {
    /// The raw requirement text of the dependency row (the git pin, the
    /// path, or the empty string for by-name / `.Blood` rows).
    #[must_use]
    pub fn pin_text(&self) -> String {
        match &self.source {
            DepSource::ByName | DepSource::Blood => String::new(),
            DepSource::Path(path) => path.clone(),
            DepSource::Git(pin) => pin.pin_text(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum TokKind {
    Ident(String),
    Str(String),
    Number(String),
    Dot,
    LBrace,
    RBrace,
    LBracket,
    RBracket,
    LParen,
    RParen,
    Colon,
    Comma,
    At,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Token {
    kind: TokKind,
    start: usize,
    end: usize,
}

/// Parses a `package.blood` manifest.
///
/// # Errors
///
/// [`ParseError`] when the manifest is not a `Package { ... }` block or
/// its modelled fields carry an unexpected shape.
pub fn parse_package(text: &str) -> Result<Package, ParseError> {
    let mut parser = Parser::new(text)?;
    parser.skip_attributes()?;
    let token = parser
        .next()
        .ok_or_else(|| ParseError::new("empty manifest: expected a `Package { ... }` block", 0))?;
    match &token.kind {
        TokKind::Ident(name) if name == "Package" => {
            parser.expect_lbrace("`{` after `Package`")?;
            let mut package = Package::default();
            parser.package_fields(&mut package)?;
            Ok(package)
        }
        _ => Err(ParseError::new(
            "expected a `Package { ... }` block",
            token.start,
        )),
    }
}

/// Parses a `workspace.blood` manifest.
///
/// # Errors
///
/// [`ParseError`] when the manifest is not a `Workspace { ... }` block
/// or its modelled fields carry an unexpected shape.
pub fn parse_workspace(text: &str) -> Result<Workspace, ParseError> {
    let mut parser = Parser::new(text)?;
    parser.skip_attributes()?;
    let token = parser.next().ok_or_else(|| {
        ParseError::new("empty manifest: expected a `Workspace { ... }` block", 0)
    })?;
    match &token.kind {
        TokKind::Ident(name) if name == "Workspace" => {
            parser.expect_lbrace("`{` after `Workspace`")?;
            let mut workspace = Workspace::default();
            parser.workspace_fields(&mut workspace)?;
            Ok(workspace)
        }
        _ => Err(ParseError::new(
            "expected a `Workspace { ... }` block",
            token.start,
        )),
    }
}

struct Parser {
    tokens: Vec<Token>,
    pos: usize,
}

impl Parser {
    fn new(text: &str) -> Result<Self, ParseError> {
        Ok(Self {
            tokens: tokenize(text)?,
            pos: 0,
        })
    }

    fn peek(&self) -> Option<&Token> {
        self.tokens.get(self.pos)
    }

    fn next(&mut self) -> Option<Token> {
        let token = self.tokens.get(self.pos).cloned();
        if token.is_some() {
            self.pos += 1;
        }
        token
    }

    fn here(&self, fallback: usize) -> usize {
        self.peek().map_or(fallback, |t| t.start)
    }

    fn skip_attributes(&mut self) -> Result<(), ParseError> {
        while matches!(self.peek().map(|t| &t.kind), Some(TokKind::At)) {
            let start = self.here(0);
            self.pos += 1;
            match self.next() {
                Some(Token {
                    kind: TokKind::Ident(_),
                    ..
                }) => {}
                _ => {
                    return Err(ParseError::new(
                        "attribute `@` must be followed by an identifier",
                        start,
                    ));
                }
            }
            if matches!(self.peek().map(|t| &t.kind), Some(TokKind::LParen)) {
                self.skip_group(&TokKind::LParen, &TokKind::RParen, "attribute arguments")?;
            }
        }
        Ok(())
    }

    fn expect_lbrace(&mut self, what: &str) -> Result<(), ParseError> {
        match self.next() {
            Some(Token {
                kind: TokKind::LBrace,
                ..
            }) => Ok(()),
            Some(other) => Err(ParseError::new(
                format!("expected {what}, found {}", describe(&other.kind)),
                other.start,
            )),
            None => Err(ParseError::new(
                format!("expected {what}, found end of file"),
                self.here(0),
            )),
        }
    }

    fn expect_colon(&mut self, field: &str) -> Result<(), ParseError> {
        match self.next() {
            Some(Token {
                kind: TokKind::Colon,
                ..
            }) => Ok(()),
            Some(other) => Err(ParseError::new(
                format!(
                    "expected `:` after `{field}`, found {}",
                    describe(&other.kind)
                ),
                other.start,
            )),
            None => Err(ParseError::new(
                format!("expected `:` after `{field}`"),
                self.here(0),
            )),
        }
    }

    fn expect_string(&mut self, field: &str) -> Result<String, ParseError> {
        self.expect_string_span(field).map(|(text, _)| text)
    }

    fn expect_string_span(&mut self, field: &str) -> Result<(String, (u32, u32)), ParseError> {
        match self.next() {
            Some(Token {
                kind: TokKind::Str(text),
                start,
                end,
            }) => {
                let span = (
                    u32::try_from(start).unwrap_or(u32::MAX),
                    u32::try_from(end).unwrap_or(u32::MAX),
                );
                Ok((text, span))
            }
            Some(other) => Err(ParseError::new(
                format!(
                    "expected a string literal for `{field}`, found {}",
                    describe(&other.kind)
                ),
                other.start,
            )),
            None => Err(ParseError::new(
                format!("expected a string literal for `{field}`"),
                self.here(0),
            )),
        }
    }

    fn skip_commas(&mut self) {
        while matches!(self.peek().map(|t| &t.kind), Some(TokKind::Comma)) {
            self.pos += 1;
        }
    }

    /// Consumes the next field name, or `None` when the block closes
    /// (`}` is consumed) — errors on any other token.
    fn next_field(&mut self, block: &str) -> Result<Option<(String, usize)>, ParseError> {
        self.skip_commas();
        match self.peek() {
            None => Err(ParseError::new(
                format!("unterminated `{block}` block: expected `}}`"),
                self.here(0),
            )),
            Some(Token {
                kind: TokKind::RBrace,
                ..
            }) => {
                self.pos += 1;
                Ok(None)
            }
            Some(Token {
                kind: TokKind::Ident(_),
                start,
                ..
            }) => {
                let start = *start;
                let Some(Token {
                    kind: TokKind::Ident(name),
                    ..
                }) = self.next()
                else {
                    return Err(ParseError::new("expected a field name", start));
                };
                Ok(Some((name, start)))
            }
            Some(other) => Err(ParseError::new(
                format!(
                    "expected a field name or `}}` in `{block}`, found {}",
                    describe(&other.kind)
                ),
                other.start,
            )),
        }
    }

    fn package_fields(&mut self, package: &mut Package) -> Result<(), ParseError> {
        while let Some((field, start)) = self.next_field("Package")? {
            self.expect_colon(&field)?;
            match field.as_str() {
                "name" => package.name = Some(self.expect_string("name")?),
                "version" => package.version = Some(self.expect_string("version")?),
                "toolchain" => package.toolchain = Some(self.expect_string("toolchain")?),
                "entry" => package.entry = Some(self.expect_string("entry")?),
                "deps" => package.deps = self.dep_array(&field, start)?,
                "test_deps" => package.test_deps = self.dep_array(&field, start)?,
                _ => self.skip_value(&field)?,
            }
        }
        Ok(())
    }

    fn workspace_fields(&mut self, workspace: &mut Workspace) -> Result<(), ParseError> {
        while let Some((field, start)) = self.next_field("Workspace")? {
            self.expect_colon(&field)?;
            match field.as_str() {
                "members" => workspace.members = self.string_array(&field, start)?,
                "toolchain" => workspace.toolchain = Some(self.expect_string("toolchain")?),
                _ => self.skip_value(&field)?,
            }
        }
        Ok(())
    }

    fn string_array(&mut self, field: &str, start: usize) -> Result<Vec<String>, ParseError> {
        match self.next() {
            Some(Token {
                kind: TokKind::LBracket,
                ..
            }) => {}
            Some(other) => {
                return Err(ParseError::new(
                    format!(
                        "expected `[` for `{field}`, found {}",
                        describe(&other.kind)
                    ),
                    other.start,
                ));
            }
            None => {
                return Err(ParseError::new(
                    format!("expected `[` for `{field}`"),
                    start,
                ));
            }
        }
        let mut out = Vec::new();
        loop {
            self.skip_commas();
            match self.peek().map(|t| &t.kind) {
                Some(TokKind::RBracket) => {
                    self.pos += 1;
                    return Ok(out);
                }
                Some(TokKind::Str(_)) => out.push(self.expect_string(field)?),
                Some(other) => {
                    return Err(ParseError::new(
                        format!(
                            "expected a string or `]` in `{field}`, found {}",
                            describe(other)
                        ),
                        self.here(start),
                    ));
                }
                None => {
                    return Err(ParseError::new(
                        format!("unterminated `{field}` list: expected `]`"),
                        self.here(start),
                    ));
                }
            }
        }
    }

    fn dep_array(&mut self, field: &str, start: usize) -> Result<Vec<Dep>, ParseError> {
        match self.next() {
            Some(Token {
                kind: TokKind::LBracket,
                ..
            }) => {}
            Some(other) => {
                return Err(ParseError::new(
                    format!(
                        "expected `[` for `{field}`, found {}",
                        describe(&other.kind)
                    ),
                    other.start,
                ));
            }
            None => {
                return Err(ParseError::new(
                    format!("expected `[` for `{field}`"),
                    start,
                ));
            }
        }
        let mut out = Vec::new();
        loop {
            self.skip_commas();
            match self.peek() {
                Some(Token {
                    kind: TokKind::RBracket,
                    ..
                }) => {
                    self.pos += 1;
                    return Ok(out);
                }
                Some(Token {
                    kind: TokKind::Ident(name),
                    start: dep_start,
                    ..
                }) if name == "Dep" => {
                    let dep_start = *dep_start;
                    out.push(self.dep(dep_start)?);
                }
                Some(other) => {
                    return Err(ParseError::new(
                        format!(
                            "expected `Dep {{ ... }}` or `]` in `{field}`, found {}",
                            describe(&other.kind)
                        ),
                        other.start,
                    ));
                }
                None => {
                    return Err(ParseError::new(
                        format!("unterminated `{field}` list: expected `]`"),
                        self.here(start),
                    ));
                }
            }
        }
    }

    fn dep(&mut self, dep_start: usize) -> Result<Dep, ParseError> {
        // Consume the `Dep` keyword.
        self.pos += 1;
        self.expect_lbrace("`{` after `Dep`")?;
        let mut name: Option<(String, (u32, u32))> = None;
        let mut source = DepSource::ByName;
        while let Some((field, start)) = self.next_field("Dep")? {
            self.expect_colon(&field)?;
            match field.as_str() {
                "name" => name = Some(self.expect_string_span("name")?),
                "source" => source = self.dep_source(start)?,
                _ => self.skip_value(&field)?,
            }
        }
        let Some((name, name_span)) = name else {
            return Err(ParseError::new("`Dep` carries no `name` field", dep_start));
        };
        Ok(Dep {
            name,
            name_span,
            source,
        })
    }

    fn dep_source(&mut self, field_start: usize) -> Result<DepSource, ParseError> {
        match self.next() {
            Some(Token {
                kind: TokKind::Dot, ..
            }) => {}
            Some(other) => {
                return Err(ParseError::new(
                    format!(
                        "expected a `.Variant` source after `source:`, found {}",
                        describe(&other.kind)
                    ),
                    other.start,
                ));
            }
            None => {
                return Err(ParseError::new(
                    "expected a `.Variant` source after `source:`",
                    field_start,
                ));
            }
        }
        let Some(Token {
            kind: TokKind::Ident(variant),
            start,
            ..
        }) = self.next()
        else {
            return Err(ParseError::new(
                "expected a source variant (`.Blood`, `.Path`, `.Git`) after `.`",
                self.here(field_start),
            ));
        };
        match variant.as_str() {
            "Blood" => Ok(DepSource::Blood),
            "Path" => self.path_source(start),
            "Git" => Ok(DepSource::Git(self.git_source(start)?)),
            other => Err(ParseError::new(
                format!(
                    "unknown dependency source `.{other}`: expected `.Blood`, `.Path {{ path }}` \
                     or `.Git {{ url, tag | branch | rev, path? }}`"
                ),
                start,
            )),
        }
    }

    fn path_source(&mut self, start: usize) -> Result<DepSource, ParseError> {
        self.expect_lbrace("`{` after `.Path`")?;
        let mut path: Option<String> = None;
        while let Some((field, _)) = self.next_field("Path")? {
            self.expect_colon(&field)?;
            if field == "path" {
                path = Some(self.expect_string("path")?);
            } else {
                self.skip_value(&field)?;
            }
        }
        let Some(path) = path else {
            return Err(ParseError::new(
                "`.Path { ... }` carries no `path` field",
                start,
            ));
        };
        Ok(DepSource::Path(path))
    }

    fn git_source(&mut self, start: usize) -> Result<GitPin, ParseError> {
        self.expect_lbrace("`{` after `.Git`")?;
        let mut url: Option<String> = None;
        let mut tag: Option<String> = None;
        let mut branch: Option<String> = None;
        let mut rev: Option<String> = None;
        let mut path: Option<String> = None;
        while let Some((field, _)) = self.next_field("Git")? {
            self.expect_colon(&field)?;
            match field.as_str() {
                "url" => url = Some(self.expect_string("url")?),
                "tag" => tag = Some(self.expect_string("tag")?),
                "branch" => branch = Some(self.expect_string("branch")?),
                "rev" => rev = Some(self.expect_string("rev")?),
                "path" => path = Some(self.expect_string("path")?),
                _ => self.skip_value(&field)?,
            }
        }
        let Some(url) = url else {
            return Err(ParseError::new(
                "`.Git { ... }` carries no `url` field",
                start,
            ));
        };
        let pins =
            usize::from(tag.is_some()) + usize::from(branch.is_some()) + usize::from(rev.is_some());
        if pins > 1 {
            return Err(ParseError::new(
                "a `.Git` source pins at most one of `tag`, `branch` or `rev`",
                start,
            ));
        }
        Ok(GitPin {
            url,
            tag,
            branch,
            rev,
            path,
        })
    }

    fn skip_value(&mut self, field: &str) -> Result<(), ParseError> {
        let Some(token) = self.next() else {
            return Err(ParseError::new(
                format!("expected a value for `{field}`"),
                self.here(0),
            ));
        };
        match token.kind {
            TokKind::Str(_) | TokKind::Number(_) => Ok(()),
            TokKind::Ident(_) => {
                // A struct literal (`windows: Windows { ... }`): skip its
                // field block too.
                if matches!(self.peek().map(|t| &t.kind), Some(TokKind::LBrace)) {
                    self.skip_group(&TokKind::LBrace, &TokKind::RBrace, field)?;
                }
                Ok(())
            }
            TokKind::Dot => {
                match self.next() {
                    Some(Token {
                        kind: TokKind::Ident(_),
                        ..
                    }) => {}
                    _ => {
                        return Err(ParseError::new(
                            format!("expected a variant name after `.` in `{field}`"),
                            token.start,
                        ));
                    }
                }
                if matches!(self.peek().map(|t| &t.kind), Some(TokKind::LBrace)) {
                    self.skip_group(&TokKind::LBrace, &TokKind::RBrace, field)?;
                }
                Ok(())
            }
            TokKind::LBrace => self.skip_rest_of_group(&TokKind::LBrace, &TokKind::RBrace, field),
            TokKind::LBracket => {
                self.skip_rest_of_group(&TokKind::LBracket, &TokKind::RBracket, field)
            }
            TokKind::LParen => self.skip_rest_of_group(&TokKind::LParen, &TokKind::RParen, field),
            TokKind::At => {
                // A stray attribute inside a value position: skip it.
                let _ = self.next();
                Ok(())
            }
            other => Err(ParseError::new(
                format!("unexpected {} as the value of `{field}`", describe(&other)),
                token.start,
            )),
        }
    }

    fn skip_group(
        &mut self,
        open: &TokKind,
        close: &TokKind,
        field: &str,
    ) -> Result<(), ParseError> {
        // The opening token is still at the cursor.
        let Some(open_token) = self.next() else {
            return Err(ParseError::new(
                format!("expected a value for `{field}`"),
                self.here(0),
            ));
        };
        if &open_token.kind != open {
            return Err(ParseError::new(
                format!("expected {} in `{field}`", describe(open)),
                open_token.start,
            ));
        }
        self.skip_rest_of_group(open, close, field)
    }

    fn skip_rest_of_group(
        &mut self,
        open: &TokKind,
        close: &TokKind,
        field: &str,
    ) -> Result<(), ParseError> {
        let mut depth = 1usize;
        loop {
            let Some(token) = self.next() else {
                return Err(ParseError::new(
                    format!("unterminated group in `{field}`"),
                    self.here(0),
                ));
            };
            if &token.kind == open {
                depth += 1;
            } else if &token.kind == close {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    return Ok(());
                }
            }
        }
    }
}

fn describe(kind: &TokKind) -> String {
    match kind {
        TokKind::Ident(name) => format!("`{name}`"),
        TokKind::Str(_) => "a string literal".to_owned(),
        TokKind::Number(n) => format!("`{n}`"),
        TokKind::Dot => "`.`".to_owned(),
        TokKind::LBrace => "`{`".to_owned(),
        TokKind::RBrace => "`}`".to_owned(),
        TokKind::LBracket => "`[`".to_owned(),
        TokKind::RBracket => "`]`".to_owned(),
        TokKind::LParen => "`(`".to_owned(),
        TokKind::RParen => "`)`".to_owned(),
        TokKind::Colon => "`:`".to_owned(),
        TokKind::Comma => "`,`".to_owned(),
        TokKind::At => "`@`".to_owned(),
    }
}

fn tokenize(text: &str) -> Result<Vec<Token>, ParseError> {
    let bytes = text.as_bytes();
    let mut out = Vec::new();
    let mut i = 0usize;
    while i < bytes.len() {
        let Some(&b) = bytes.get(i) else {
            break;
        };
        match b {
            b' ' | b'\t' | b'\r' | b'\n' => i += 1,
            b'/' if bytes.get(i + 1) == Some(&b'/') => {
                while i < bytes.len() && bytes.get(i) != Some(&b'\n') {
                    i += 1;
                }
            }
            b'/' if bytes.get(i + 1) == Some(&b'*') => {
                return Err(ParseError::new(
                    "block comments are not Blood syntax (`//` and `///` only)",
                    i,
                ));
            }
            b'"' => out.push(lex_string(text, bytes, &mut i)?),
            b'a'..=b'z' | b'A'..=b'Z' | b'_' => out.push(lex_ident(text, bytes, &mut i)?),
            b'0'..=b'9' => out.push(lex_number(text, bytes, &mut i)?),
            _ => {
                let kind = match b {
                    b'.' => TokKind::Dot,
                    b'{' => TokKind::LBrace,
                    b'}' => TokKind::RBrace,
                    b'[' => TokKind::LBracket,
                    b']' => TokKind::RBracket,
                    b'(' => TokKind::LParen,
                    b')' => TokKind::RParen,
                    b':' => TokKind::Colon,
                    b',' => TokKind::Comma,
                    b'@' => TokKind::At,
                    other => {
                        return Err(ParseError::new(
                            format!("unexpected character `{}`", char::from(other)),
                            i,
                        ));
                    }
                };
                out.push(Token {
                    kind,
                    start: i,
                    end: i + 1,
                });
                i += 1;
            }
        }
    }
    Ok(out)
}

fn lex_string(text: &str, bytes: &[u8], i: &mut usize) -> Result<Token, ParseError> {
    let start = *i;
    *i += 1;
    let mut value = String::new();
    let mut closed = false;
    while *i < bytes.len() {
        let Some(&c) = bytes.get(*i) else {
            break;
        };
        match c {
            b'"' => {
                *i += 1;
                closed = true;
                break;
            }
            b'\\' => {
                *i += 1;
                let Some(&esc) = bytes.get(*i) else {
                    break;
                };
                let decoded = match esc {
                    b'n' => '\n',
                    b't' => '\t',
                    b'r' => '\r',
                    b'0' => '\0',
                    b'\\' => '\\',
                    b'"' => '"',
                    b'\'' => '\'',
                    other => char::from(other),
                };
                value.push(decoded);
                *i += 1;
            }
            _ => {
                let Some(ch) = text.get(*i..).and_then(|s| s.chars().next()) else {
                    break;
                };
                value.push(ch);
                *i += ch.len_utf8();
            }
        }
    }
    if !closed {
        return Err(ParseError::new("unterminated string literal", start));
    }
    Ok(Token {
        kind: TokKind::Str(value),
        start,
        end: *i,
    })
}

fn lex_ident(text: &str, bytes: &[u8], i: &mut usize) -> Result<Token, ParseError> {
    let start = *i;
    *i += 1;
    while let Some(&c) = bytes.get(*i) {
        if c.is_ascii_alphanumeric() || c == b'_' {
            *i += 1;
        } else {
            break;
        }
    }
    let Some(name) = text.get(start..*i) else {
        return Err(ParseError::new("invalid identifier", start));
    };
    Ok(Token {
        kind: TokKind::Ident(name.to_owned()),
        start,
        end: *i,
    })
}

fn lex_number(text: &str, bytes: &[u8], i: &mut usize) -> Result<Token, ParseError> {
    let start = *i;
    *i += 1;
    while let Some(&c) = bytes.get(*i) {
        if c.is_ascii_digit() || c == b'.' || c == b'_' {
            *i += 1;
        } else {
            break;
        }
    }
    let Some(number) = text.get(start..*i) else {
        return Err(ParseError::new("invalid number", start));
    };
    Ok(Token {
        kind: TokKind::Number(number.to_owned()),
        start,
        end: *i,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_a_minimal_package() {
        let pkg = parse_package("Package {\n    name: \"app\"\n}\n").expect("parse");
        assert_eq!(pkg.name.as_deref(), Some("app"));
        assert_eq!(pkg.version, None);
        assert!(pkg.deps.is_empty(), "no deps in the minimal manifest");
    }

    #[test]
    fn parses_the_real_coag_root_manifest() {
        let text = r#"/// `coag`: the campaign engine.
Package {
    name: "coag"
    version: "0.1.0"
    caps: []
    test_caps: [.Clock, .Env, .Fs, .Scheduler, .Stdio]
    test_deps: [
        Dep { name: "coag.corpus", source: .Path { path: "corpus" }, caps: [.Fs] },
        Dep { name: "verify", source: .Blood },
    ]
}
"#;
        let pkg = parse_package(text).expect("parse");
        assert_eq!(pkg.name.as_deref(), Some("coag"));
        assert_eq!(pkg.version.as_deref(), Some("0.1.0"));
        assert_eq!(pkg.test_deps.len(), 2);
        let corpus = pkg.test_deps.first().expect("row");
        assert_eq!(corpus.name, "coag.corpus");
        assert_eq!(corpus.source, DepSource::Path("corpus".to_owned()));
        let verify = pkg.test_deps.get(1).expect("row");
        assert_eq!(verify.name, "verify");
        assert_eq!(verify.source, DepSource::Blood);
    }

    #[test]
    fn parses_git_pins_and_by_name_deps() {
        let text = r#"Package {
    name: "fuzz"
    deps: [
        Dep { name: "coag.campaign", source: .Git { url: "https://github.com/elcoosp/coag", rev: "v0.1.0", path: "campaign" }, caps: [.Clock] }
        Dep { name: "glotte.data", caps: [] }
    ]
    batches: [
        Batch { name: "fuzz", include: ["*.blood", "sub/**"], exclude: ["*_tests.blood"] }
    ]
}
"#;
        let pkg = parse_package(text).expect("parse");
        assert_eq!(pkg.deps.len(), 2);
        let git = pkg.deps.first().expect("row");
        assert_eq!(git.name, "coag.campaign");
        match &git.source {
            DepSource::Git(pin) => {
                assert_eq!(pin.url, "https://github.com/elcoosp/coag");
                assert_eq!(pin.rev.as_deref(), Some("v0.1.0"));
                assert_eq!(pin.path.as_deref(), Some("campaign"));
                assert_eq!(pin.pin_text(), "v0.1.0");
            }
            other => assert_eq!(other, &DepSource::ByName, "git source expected: {other:?}"),
        }
        let by_name = pkg.deps.get(1).expect("row");
        assert_eq!(by_name.source, DepSource::ByName);
    }

    #[test]
    fn parses_the_real_workspace_files() {
        let coag = r#"/// The coag workspace.
Workspace {
    members: [".", "corpus", "campaign", "sched", "cov", "fit", "gram", "report", "cli", "cli/api", "gates", "examples"]
    toolchain: "0.0.25"
}
"#;
        let ws = parse_workspace(coag).expect("parse");
        assert_eq!(ws.members.len(), 12);
        assert_eq!(ws.members.first().map(String::as_str), Some("."));
        assert_eq!(ws.toolchain.as_deref(), Some("0.0.25"));

        let clot = r#"Workspace {
    toolchain: "0.0.25"
    members: ["pkg/*", "examples/blog", "bench"]
    grants: [
        Grant { via: ["sql.sqlite", "bsqlite"], caps: [.Clock, .Fs, .Process, .Stdio, .Tty] }
    ]
}
"#;
        let ws = parse_workspace(clot).expect("parse");
        assert_eq!(ws.members, vec!["pkg/*", "examples/blog", "bench"]);
    }

    #[test]
    fn unknown_fields_are_skipped_by_balanced_scanning() {
        let text = r#"Package {
    name: "ui.app"
    windows: Windows { icon: "a.ico", product: "App", company: "X" }
    trust: .Trusted
    src: "src"
    unloaded: ["x", "y"]
    fn_like: some_ident
}

"#;
        let pkg = parse_package(text).expect("parse");
        assert_eq!(pkg.name.as_deref(), Some("ui.app"));
    }

    #[test]
    fn malformed_manifests_fail_closed() {
        let err = parse_package("Package { name: \"app\"").expect_err("unterminated");
        assert!(err.message.contains("unterminated"), "{err}");
        let err = parse_package("Crate { name: \"app\" }").expect_err("wrong block");
        assert!(err.message.contains("Package"), "{err}");
        let err = parse_package("Package { name: app }").expect_err("unquoted name");
        assert!(err.message.contains("string literal"), "{err}");
        let err = parse_package("Package {\n    /* block */\n    name: \"a\"\n}")
            .expect_err("block comment");
        assert!(err.message.contains("block comments"), "{err}");
    }

    #[test]
    fn package_name_is_required_and_dep_names_are_required() {
        let pkg = parse_package("Package { version: \"0.1.0\" }").expect("parse");
        assert_eq!(pkg.name, None);
        let err =
            parse_package("Package { deps: [Dep { source: .Blood }] }").expect_err("no dep name");
        assert!(err.message.contains("`Dep` carries no `name`"), "{err}");
    }

    #[test]
    fn source_variants_validate() {
        let err =
            parse_package("Package { name: \"a\" deps: [Dep { name: \"b\", source: .Nope }] }")
                .expect_err("unknown source");
        assert!(err.message.contains("unknown dependency source"), "{err}");
        let err = parse_package(
            "Package { name: \"a\" deps: [Dep { name: \"b\", source: .Git { url: \"u\", tag: \"t\", rev: \"r\" } }] }",
        )
        .expect_err("two pins");
        assert!(err.message.contains("at most one"), "{err}");
        let err = parse_package(
            "Package { name: \"a\" deps: [Dep { name: \"b\", source: .Git { rev: \"r\" } }] }",
        )
        .expect_err("no url");
        assert!(err.message.contains("no `url`"), "{err}");
    }
}
