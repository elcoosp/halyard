//! The CEL-subset expression evaluator behind the `[[policy]]` `cel`
//! gate (M12 step 2, ADR-0069).
//!
//! A small, pure, deterministic subset of the CEL grammar the M12 row
//! names: boolean logic (`&&`, `||`, `!`), comparisons (`==`, `!=`, `<`,
//! `<=`, `>`, `>=`), membership (`in`), integer and string arithmetic
//! (`+`, `-`), the three literal shapes (int, string, bool) plus list
//! and map literals, field access (`r.package`), free functions
//! (`ts("2027-01-01T00:00:00Z")`) and the string/list methods the gate
//! expressions need (`startsWith`, `endsWith`, `contains`, `matches`
//! with the shared glob grammar, `size`, `exists`, `all`).
//!
//! No I/O, no clock, no randomness: an expression is a pure function of
//! the variable map the caller passes in (the policy gate passes the
//! pending plan and the clock input), so the whole evaluator is
//! offline-testable. A syntax error is refused at config resolve; an
//! evaluation error (unknown variable, type mismatch) is returned as an
//! `Err` the gate turns into a fail-closed verdict.

use std::collections::BTreeMap;

/// A CEL value.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Value {
    /// A boolean.
    Bool(bool),
    /// A 64-bit signed integer.
    Int(i64),
    /// A string.
    Str(String),
    /// A list.
    List(Vec<Value>),
    /// A map keyed by string.
    Map(BTreeMap<String, Value>),
}

impl Value {
    /// The type name the error messages use.
    fn type_name(&self) -> &'static str {
        match self {
            Self::Bool(_) => "bool",
            Self::Int(_) => "int",
            Self::Str(_) => "string",
            Self::List(_) => "list",
            Self::Map(_) => "map",
        }
    }
}

/// One lexical token.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Token {
    Ident(String),
    Int(i64),
    Str(String),
    True,
    False,
    LParen,
    RParen,
    LBracket,
    RBracket,
    LBrace,
    RBrace,
    Comma,
    Colon,
    Dot,
    AndAnd,
    OrOr,
    Bang,
    EqEq,
    NotEq,
    Lt,
    Le,
    Gt,
    Ge,
    In,
    Plus,
    Minus,
}

/// The binary operators.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum BinOp {
    Or,
    And,
    Eq,
    NotEq,
    Lt,
    Le,
    Gt,
    Ge,
    In,
    Add,
    Sub,
}

/// The expression tree.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Expr {
    Bool(bool),
    Int(i64),
    Str(String),
    Ident(String),
    List(Vec<Expr>),
    Map(Vec<(String, Expr)>),
    Field(Box<Expr>, String),
    Call {
        receiver: Option<Box<Expr>>,
        name: String,
        args: Vec<Expr>,
    },
    Not(Box<Expr>),
    Neg(Box<Expr>),
    Binary(BinOp, Box<Expr>, Box<Expr>),
}

/// Checks that `text` is a well-formed expression without evaluating
/// it (the config-resolve gate: a typo refuses before any run).
pub fn validate(text: &str) -> Result<(), String> {
    parse(text).map(|_| ())
}

/// Evaluates `text` over `vars` (the free identifiers the expression
/// may read). Returns the value; a non-bool result is the caller's to
/// refuse (the policy gate requires a boolean).
pub fn evaluate(text: &str, vars: &BTreeMap<String, Value>) -> Result<Value, String> {
    let expr = parse(text)?;
    let env: Vec<(String, Value)> = vars
        .iter()
        .map(|(key, value)| (key.clone(), value.clone()))
        .collect();
    eval(&expr, &env)
}

/// `of`-style value constructors the policy gate builds its context
/// with.
impl Value {
    /// A string value.
    pub fn string(text: &str) -> Self {
        Self::Str(text.to_owned())
    }
}

/// The deepest syntactic nesting the parser admits (a runaway or
/// generated expression refuses instead of exhausting the stack).
const MAX_DEPTH: usize = 32;
/// The largest expression tree the evaluator admits (the AST is walked
/// recursively, so the node count bounds the evaluation depth too).
const MAX_NODES: usize = 128;

fn parse(text: &str) -> Result<Expr, String> {
    let tokens = lex(text)?;
    let mut parser = Parser {
        tokens,
        at: 0,
        depth: 0,
    };
    let expr = parser.or()?;
    if let Some(extra) = parser.peek() {
        return Err(format!("unexpected token {extra:?} after the expression"));
    }
    if node_count(&expr) > MAX_NODES {
        return Err(format!(
            "the expression carries more than {MAX_NODES} nodes — split it or keep it small"
        ));
    }
    Ok(expr)
}

/// Counts the expression tree's nodes without recursion (a left-deep
/// binary chain would recurse as deep as it is long).
fn node_count(root: &Expr) -> usize {
    let mut stack = vec![root];
    let mut count = 0;
    while let Some(node) = stack.pop() {
        count += 1;
        match node {
            Expr::Binary(_, left, right) => {
                stack.push(left);
                stack.push(right);
            }
            Expr::Not(inner) | Expr::Neg(inner) | Expr::Field(inner, _) => stack.push(inner),
            Expr::Call { receiver, args, .. } => {
                if let Some(receiver) = receiver.as_deref() {
                    stack.push(receiver);
                }
                stack.extend(args.iter());
            }
            Expr::List(items) => stack.extend(items.iter()),
            Expr::Map(entries) => stack.extend(entries.iter().map(|(_, value)| value)),
            Expr::Bool(_) | Expr::Int(_) | Expr::Str(_) | Expr::Ident(_) => {}
        }
    }
    count
}

struct Parser {
    tokens: Vec<Token>,
    at: usize,
    depth: usize,
}

impl Parser {
    fn peek(&self) -> Option<&Token> {
        self.tokens.get(self.at)
    }

    fn next(&mut self) -> Option<Token> {
        let token = self.tokens.get(self.at).cloned();
        if token.is_some() {
            self.at += 1;
        }
        token
    }

    fn eat(&mut self, expected: &Token) -> bool {
        if self.peek() == Some(expected) {
            self.at += 1;
            true
        } else {
            false
        }
    }

    fn expect(&mut self, expected: &Token, what: &str) -> Result<(), String> {
        if self.eat(expected) {
            Ok(())
        } else {
            Err(format!("expected {what}"))
        }
    }

    fn or(&mut self) -> Result<Expr, String> {
        let mut left = self.and()?;
        while self.eat(&Token::OrOr) {
            let right = self.and()?;
            left = Expr::Binary(BinOp::Or, Box::new(left), Box::new(right));
        }
        Ok(left)
    }

    fn and(&mut self) -> Result<Expr, String> {
        let mut left = self.compare()?;
        while self.eat(&Token::AndAnd) {
            let right = self.compare()?;
            left = Expr::Binary(BinOp::And, Box::new(left), Box::new(right));
        }
        Ok(left)
    }

    fn compare(&mut self) -> Result<Expr, String> {
        let left = self.add()?;
        let op = match self.peek() {
            Some(Token::EqEq) => Some(BinOp::Eq),
            Some(Token::NotEq) => Some(BinOp::NotEq),
            Some(Token::Lt) => Some(BinOp::Lt),
            Some(Token::Le) => Some(BinOp::Le),
            Some(Token::Gt) => Some(BinOp::Gt),
            Some(Token::Ge) => Some(BinOp::Ge),
            Some(Token::In) => Some(BinOp::In),
            _ => None,
        };
        let Some(op) = op else {
            return Ok(left);
        };
        self.next();
        let right = self.add()?;
        Ok(Expr::Binary(op, Box::new(left), Box::new(right)))
    }

    fn add(&mut self) -> Result<Expr, String> {
        let mut left = self.unary()?;
        loop {
            let op = if self.eat(&Token::Plus) {
                BinOp::Add
            } else if self.eat(&Token::Minus) {
                BinOp::Sub
            } else {
                break;
            };
            let right = self.unary()?;
            left = Expr::Binary(op, Box::new(left), Box::new(right));
        }
        Ok(left)
    }

    fn unary(&mut self) -> Result<Expr, String> {
        self.depth += 1;
        if self.depth > MAX_DEPTH {
            return Err(format!(
                "the expression nests deeper than {MAX_DEPTH} levels"
            ));
        }
        let result = if self.eat(&Token::Bang) {
            self.unary().map(|inner| Expr::Not(Box::new(inner)))
        } else if self.eat(&Token::Minus) {
            self.unary().map(|inner| Expr::Neg(Box::new(inner)))
        } else {
            self.postfix()
        };
        self.depth -= 1;
        result
    }

    fn postfix(&mut self) -> Result<Expr, String> {
        let mut expr = self.primary()?;
        while self.eat(&Token::Dot) {
            let Some(Token::Ident(name)) = self.next() else {
                return Err("expected a field or method name after `.`".to_owned());
            };
            if self.eat(&Token::LParen) {
                let args = self.arguments()?;
                expr = Expr::Call {
                    receiver: Some(Box::new(expr)),
                    name,
                    args,
                };
            } else {
                expr = Expr::Field(Box::new(expr), name);
            }
        }
        Ok(expr)
    }

    fn arguments(&mut self) -> Result<Vec<Expr>, String> {
        let mut args = Vec::new();
        if self.eat(&Token::RParen) {
            return Ok(args);
        }
        loop {
            args.push(self.or()?);
            if self.eat(&Token::Comma) {
                continue;
            }
            self.expect(&Token::RParen, "`)` after the arguments")?;
            return Ok(args);
        }
    }

    fn primary(&mut self) -> Result<Expr, String> {
        match self.next() {
            Some(Token::True) => Ok(Expr::Bool(true)),
            Some(Token::False) => Ok(Expr::Bool(false)),
            Some(Token::Int(value)) => Ok(Expr::Int(value)),
            Some(Token::Str(value)) => Ok(Expr::Str(value)),
            Some(Token::Ident(name)) => {
                if self.eat(&Token::LParen) {
                    let args = self.arguments()?;
                    Ok(Expr::Call {
                        receiver: None,
                        name,
                        args,
                    })
                } else {
                    Ok(Expr::Ident(name))
                }
            }
            Some(Token::LParen) => {
                let inner = self.or()?;
                self.expect(&Token::RParen, "`)`")?;
                Ok(inner)
            }
            Some(Token::LBracket) => {
                let mut items = Vec::new();
                if self.eat(&Token::RBracket) {
                    return Ok(Expr::List(items));
                }
                loop {
                    items.push(self.or()?);
                    if self.eat(&Token::Comma) {
                        continue;
                    }
                    self.expect(&Token::RBracket, "`]` after the list")?;
                    return Ok(Expr::List(items));
                }
            }
            Some(Token::LBrace) => {
                let mut entries = Vec::new();
                if self.eat(&Token::RBrace) {
                    return Ok(Expr::Map(entries));
                }
                loop {
                    let Some(Token::Str(key)) = self.next() else {
                        return Err("expected a string key in the map literal".to_owned());
                    };
                    self.expect(&Token::Colon, "`:` after the map key")?;
                    let value = self.or()?;
                    entries.push((key, value));
                    if self.eat(&Token::Comma) {
                        continue;
                    }
                    self.expect(&Token::RBrace, "`}` after the map")?;
                    return Ok(Expr::Map(entries));
                }
            }
            Some(other) => Err(format!("unexpected token {other:?}")),
            None => Err("unexpected end of expression".to_owned()),
        }
    }
}

fn lex(text: &str) -> Result<Vec<Token>, String> {
    let chars: Vec<char> = text.chars().collect();
    let mut tokens = Vec::new();
    let mut at = 0;
    while let Some(&c) = chars.get(at) {
        match c {
            ' ' | '\t' | '\n' | '\r' => {
                at += 1;
            }
            '(' => {
                tokens.push(Token::LParen);
                at += 1;
            }
            ')' => {
                tokens.push(Token::RParen);
                at += 1;
            }
            '[' => {
                tokens.push(Token::LBracket);
                at += 1;
            }
            ']' => {
                tokens.push(Token::RBracket);
                at += 1;
            }
            '{' => {
                tokens.push(Token::LBrace);
                at += 1;
            }
            '}' => {
                tokens.push(Token::RBrace);
                at += 1;
            }
            ',' => {
                tokens.push(Token::Comma);
                at += 1;
            }
            ':' => {
                tokens.push(Token::Colon);
                at += 1;
            }
            '.' => {
                tokens.push(Token::Dot);
                at += 1;
            }
            '+' => {
                tokens.push(Token::Plus);
                at += 1;
            }
            '-' => {
                tokens.push(Token::Minus);
                at += 1;
            }
            '&' | '|' | '!' | '=' | '<' | '>' => {
                let (token, width) = lex_operator(&chars, at)?;
                tokens.push(token);
                at += width;
            }
            '"' | '\'' => {
                let (value, width) = lex_string(&chars, at)?;
                tokens.push(Token::Str(value));
                at += width;
            }
            c if c.is_ascii_digit() => {
                let (value, width) = lex_number(&chars, at)?;
                tokens.push(Token::Int(value));
                at += width;
            }
            c if c.is_alphabetic() || c == '_' => {
                let (word, width) = lex_word(&chars, at);
                tokens.push(match word.as_str() {
                    "true" => Token::True,
                    "false" => Token::False,
                    "in" => Token::In,
                    _ => Token::Ident(word),
                });
                at += width;
            }
            other => return Err(format!("unexpected character `{other}` in the expression")),
        }
    }
    Ok(tokens)
}

/// The one- and two-character operators starting at `at`: the token and
/// the width consumed.
fn lex_operator(chars: &[char], at: usize) -> Result<(Token, usize), String> {
    let first = chars.get(at).copied().unwrap_or_default();
    let second = chars.get(at + 1).copied();
    let token = match (first, second) {
        ('&', Some('&')) => (Token::AndAnd, 2),
        ('|', Some('|')) => (Token::OrOr, 2),
        ('!', Some('=')) => (Token::NotEq, 2),
        ('=', Some('=')) => (Token::EqEq, 2),
        ('<', Some('=')) => (Token::Le, 2),
        ('>', Some('=')) => (Token::Ge, 2),
        ('!', _) => (Token::Bang, 1),
        ('<', _) => (Token::Lt, 1),
        ('>', _) => (Token::Gt, 1),
        ('&', _) => return Err("bare `&` — the boolean operator is `&&`".to_owned()),
        ('|', _) => return Err("bare `|` — the boolean operator is `||`".to_owned()),
        _ => return Err("bare `=` — the equality operator is `==`".to_owned()),
    };
    Ok(token)
}

/// One string literal starting at `at` (either quote style, with the
/// documented escapes): the value and the width consumed.
fn lex_string(chars: &[char], at: usize) -> Result<(String, usize), String> {
    let quote = chars.get(at).copied().unwrap_or_default();
    let mut width = 1;
    let mut value = String::new();
    while let Some(&ch) = chars.get(at + width) {
        width += 1;
        if ch == quote {
            return Ok((value, width));
        }
        if ch != '\\' {
            value.push(ch);
            continue;
        }
        let Some(&escaped) = chars.get(at + width) else {
            return Err("unterminated escape in the string literal".to_owned());
        };
        width += 1;
        value.push(match escaped {
            'n' => '\n',
            't' => '\t',
            '\\' => '\\',
            '"' => '"',
            '\'' => '\'',
            other => return Err(format!("unknown escape `\\{other}` in a string")),
        });
    }
    Err("unterminated string literal".to_owned())
}

/// One integer literal starting at `at`: the value and the width
/// consumed.
fn lex_number(chars: &[char], at: usize) -> Result<(i64, usize), String> {
    let mut width = 0;
    while chars.get(at + width).is_some_and(char::is_ascii_digit) {
        width += 1;
    }
    let digits: String = chars.get(at..at + width).unwrap_or(&[]).iter().collect();
    digits
        .parse::<i64>()
        .map(|value| (value, width))
        .map_err(|_| format!("invalid integer literal {digits}"))
}

/// One identifier starting at `at`: the word and the width consumed.
fn lex_word(chars: &[char], at: usize) -> (String, usize) {
    let mut width = 0;
    while chars
        .get(at + width)
        .is_some_and(|ch| ch.is_alphanumeric() || *ch == '_')
    {
        width += 1;
    }
    let word: String = chars.get(at..at + width).unwrap_or(&[]).iter().collect();
    (word, width)
}

type Env = Vec<(String, Value)>;

fn lookup(env: &Env, name: &str) -> Option<Value> {
    env.iter()
        .rev()
        .find(|(key, _)| key == name)
        .map(|(_, value)| value.clone())
}

fn eval(expr: &Expr, env: &Env) -> Result<Value, String> {
    match expr {
        Expr::Bool(value) => Ok(Value::Bool(*value)),
        Expr::Int(value) => Ok(Value::Int(*value)),
        Expr::Str(value) => Ok(Value::Str(value.clone())),
        Expr::Ident(name) => lookup(env, name).ok_or_else(|| format!("unknown variable `{name}`")),
        Expr::List(items) => {
            let mut values = Vec::with_capacity(items.len());
            for item in items {
                values.push(eval(item, env)?);
            }
            Ok(Value::List(values))
        }
        Expr::Map(entries) => {
            let mut map = BTreeMap::new();
            for (key, value) in entries {
                map.insert(key.clone(), eval(value, env)?);
            }
            Ok(Value::Map(map))
        }
        Expr::Field(target, field) => match eval(target, env)? {
            Value::Map(map) => map
                .get(field)
                .cloned()
                .ok_or_else(|| format!("no field `{field}` on the value")),
            other => Err(format!(
                "field access `.{field}` on a {} value",
                other.type_name()
            )),
        },
        Expr::Not(inner) => match eval(inner, env)? {
            Value::Bool(value) => Ok(Value::Bool(!value)),
            other => Err(format!("`!` on a {} value", other.type_name())),
        },
        Expr::Neg(inner) => match eval(inner, env)? {
            Value::Int(value) => value
                .checked_neg()
                .map(Value::Int)
                .ok_or_else(|| "integer overflow in the unary `-`".to_owned()),
            other => Err(format!("unary `-` on a {} value", other.type_name())),
        },
        Expr::Binary(op, left, right) => eval_binary(*op, left, right, env),
        Expr::Call {
            receiver,
            name,
            args,
        } => eval_call(receiver.as_deref(), name, args, env),
    }
}

fn eval_binary(op: BinOp, left: &Expr, right: &Expr, env: &Env) -> Result<Value, String> {
    // Short-circuit the boolean connectives before evaluating the right.
    if op == BinOp::And {
        let left = eval(left, env)?;
        return match left {
            Value::Bool(false) => Ok(Value::Bool(false)),
            Value::Bool(true) => match eval(right, env)? {
                Value::Bool(value) => Ok(Value::Bool(value)),
                other => Err(format!("`&&` on a {} value", other.type_name())),
            },
            other => Err(format!("`&&` on a {} value", other.type_name())),
        };
    }
    if op == BinOp::Or {
        let left = eval(left, env)?;
        return match left {
            Value::Bool(true) => Ok(Value::Bool(true)),
            Value::Bool(false) => match eval(right, env)? {
                Value::Bool(value) => Ok(Value::Bool(value)),
                other => Err(format!("`||` on a {} value", other.type_name())),
            },
            other => Err(format!("`||` on a {} value", other.type_name())),
        };
    }
    let left = eval(left, env)?;
    let right = eval(right, env)?;
    match op {
        BinOp::Eq => Ok(Value::Bool(left == right)),
        BinOp::NotEq => Ok(Value::Bool(left != right)),
        BinOp::Lt | BinOp::Le | BinOp::Gt | BinOp::Ge => match (&left, &right) {
            (Value::Int(a), Value::Int(b)) => Ok(Value::Bool(match op {
                BinOp::Lt => a < b,
                BinOp::Le => a <= b,
                BinOp::Gt => a > b,
                _ => a >= b,
            })),
            (Value::Str(a), Value::Str(b)) => Ok(Value::Bool(match op {
                BinOp::Lt => a < b,
                BinOp::Le => a <= b,
                BinOp::Gt => a > b,
                _ => a >= b,
            })),
            _ => Err(format!(
                "cannot order {} against {}",
                left.type_name(),
                right.type_name()
            )),
        },
        BinOp::In => match &right {
            Value::List(items) => Ok(Value::Bool(items.iter().any(|item| item == &left))),
            Value::Map(map) => match &left {
                Value::Str(key) => Ok(Value::Bool(map.contains_key(key))),
                other => Err(format!(
                    "`in` a map needs a string key, got {}",
                    other.type_name()
                )),
            },
            other => Err(format!(
                "`in` needs a list or map on the right, got a {} value",
                other.type_name()
            )),
        },
        BinOp::Add => match (&left, &right) {
            (Value::Int(a), Value::Int(b)) => a
                .checked_add(*b)
                .map(Value::Int)
                .ok_or_else(|| "integer overflow in `+`".to_owned()),
            (Value::Str(a), Value::Str(b)) => Ok(Value::Str(format!("{a}{b}"))),
            _ => Err(format!(
                "cannot add {} and {}",
                left.type_name(),
                right.type_name()
            )),
        },
        BinOp::Sub => match (&left, &right) {
            (Value::Int(a), Value::Int(b)) => a
                .checked_sub(*b)
                .map(Value::Int)
                .ok_or_else(|| "integer overflow in `-`".to_owned()),
            _ => Err(format!(
                "cannot subtract {} from {}",
                right.type_name(),
                left.type_name()
            )),
        },
        BinOp::And | BinOp::Or => Err("boolean operator reached the value path".to_owned()),
    }
}

fn eval_call(
    receiver: Option<&Expr>,
    name: &str,
    args: &[Expr],
    env: &Env,
) -> Result<Value, String> {
    let Some(receiver) = receiver else {
        return eval_free_call(name, args, env);
    };
    // The quantifiers bind a variable: their body is evaluated per item.
    if name == "exists" || name == "all" {
        return eval_quantifier(name, eval(receiver, env)?, args, env);
    }
    let target = eval(receiver, env)?;
    let expected = match (name, &target) {
        ("size", _) => 0,
        ("contains" | "startsWith" | "endsWith" | "matches", _) => 1,
        _ => args.len(),
    };
    if args.len() != expected {
        return Err(format!(
            "`{name}` takes {expected} argument(s), got {}",
            args.len()
        ));
    }
    let mut values = Vec::with_capacity(args.len());
    for arg in args {
        values.push(eval(arg, env)?);
    }
    let string_arg = |index: usize| match values.get(index) {
        Some(Value::Str(text)) => Ok(text.clone()),
        Some(other) => Err(format!(
            "`{name}` expects a string argument, got {}",
            other.type_name()
        )),
        None => Err(format!("`{name}` is missing its argument")),
    };
    match (target, name) {
        (Value::Str(text), "startsWith") => Ok(Value::Bool(text.starts_with(&string_arg(0)?))),
        (Value::Str(text), "endsWith") => Ok(Value::Bool(text.ends_with(&string_arg(0)?))),
        (Value::Str(text), "contains") => Ok(Value::Bool(text.contains(&string_arg(0)?))),
        (Value::Str(text), "matches") => Ok(Value::Bool(crate::glob::matches_name(
            &string_arg(0)?,
            &text,
        ))),
        (Value::Str(text), "size") => Ok(Value::Int(
            i64::try_from(text.chars().count()).unwrap_or(i64::MAX),
        )),
        (Value::List(items), "size") => {
            Ok(Value::Int(i64::try_from(items.len()).unwrap_or(i64::MAX)))
        }
        (Value::List(items), "contains") => {
            let needle = values
                .first()
                .ok_or_else(|| "`contains` is missing its argument".to_owned())?;
            Ok(Value::Bool(items.iter().any(|item| item == needle)))
        }
        (Value::Map(map), "size") => Ok(Value::Int(i64::try_from(map.len()).unwrap_or(i64::MAX))),
        (Value::Map(map), "contains") => {
            let key = string_arg(0)?;
            Ok(Value::Bool(map.contains_key(&key)))
        }
        (other, name) => Err(format!(
            "no method `{name}` on a {} value",
            other.type_name()
        )),
    }
}

fn eval_free_call(name: &str, args: &[Expr], env: &Env) -> Result<Value, String> {
    match name {
        "ts" => {
            let [arg] = args else {
                return Err("`ts` takes exactly one RFC 3339 UTC string".to_owned());
            };
            let Value::Str(text) = eval(arg, env)? else {
                return Err("`ts` takes a string".to_owned());
            };
            let unix = crate::policy::parse_rfc3339_utc(&text)
                .ok_or_else(|| format!("`ts` got a non-RFC-3339-UTC timestamp {text:?}"))?;
            Ok(Value::Int(i64::try_from(unix).unwrap_or(i64::MAX)))
        }
        other => Err(format!("unknown function `{other}`")),
    }
}

fn eval_quantifier(name: &str, target: Value, args: &[Expr], env: &Env) -> Result<Value, String> {
    let Value::List(items) = target else {
        return Err(format!("`{name}` runs over a list"));
    };
    let [variable, body] = args else {
        return Err(format!("`{name}` takes a variable name and a body"));
    };
    let Expr::Ident(variable) = variable else {
        return Err(format!("`{name}`'s first argument is a variable name"));
    };
    for item in items {
        let mut scoped = env.clone();
        scoped.push((variable.clone(), item));
        let value = eval(body, &scoped)?;
        let Value::Bool(value) = value else {
            return Err(format!("`{name}`'s body is not a boolean"));
        };
        if name == "exists" && value {
            return Ok(Value::Bool(true));
        }
        if name == "all" && !value {
            return Ok(Value::Bool(false));
        }
    }
    Ok(Value::Bool(name == "all"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn context() -> BTreeMap<String, Value> {
        let release = |package: &str, bump: &str, level: i64| {
            let mut row = BTreeMap::new();
            row.insert("package".to_owned(), Value::Str(package.to_owned()));
            row.insert("bump".to_owned(), Value::Str(bump.to_owned()));
            row.insert("bump_level".to_owned(), Value::Int(level));
            Value::Map(row)
        };
        let mut vars = BTreeMap::new();
        vars.insert("now".to_owned(), Value::Int(1_800_000_000));
        vars.insert(
            "packages".to_owned(),
            Value::List(vec![
                Value::Str("core".to_owned()),
                Value::Str("core-utils".to_owned()),
                Value::Str("@scope/app".to_owned()),
            ]),
        );
        vars.insert(
            "releases".to_owned(),
            Value::List(vec![
                release("core", "minor", 2),
                release("app", "patch", 1),
            ]),
        );
        vars
    }

    fn truth(text: &str) -> bool {
        match evaluate(text, &context()) {
            Ok(Value::Bool(value)) => value,
            other => panic!("expected a bool from {text:?}, got {other:?}"),
        }
    }

    #[test]
    fn comparisons_arithmetic_and_logic_evaluate() {
        assert!(truth("1 + 2 == 3"));
        assert!(truth("now > ts(\"2027-01-01T00:00:00Z\")"));
        assert!(truth("\"a\" + \"b\" == \"ab\""));
        assert!(truth("true && !false"));
        assert!(truth("false || true"));
        assert!(!truth("1 > 2 || 2 > 3"));
        assert!(truth("10 - 3 == 7"));
        assert!(truth("\"abc\" < \"abd\""));
        assert!(truth("2 <= 2 && 2 >= 2"));
        assert!(truth("\"abc\" <= \"abc\" && \"abd\" >= \"abc\""));
        assert!(!truth("3 <= 2"));
        assert!(truth("1 != 2"));
        assert!(!truth("2 != 2"));
        assert!(truth("ts(\"1970-01-01T00:00:00Z\") == 0"));
        assert!(truth("ts(\"2027-01-01T00:00:00Z\") == 1798761600"));
        assert!(truth("ts(\"2024-02-29T12:34:56Z\") == 1709210096"));
    }

    #[test]
    fn the_connectives_short_circuit_and_arithmetic_refuses_to_wrap() {
        assert!(
            evaluate("false && (1 < \"a\")", &context()).is_ok_and(|v| v == Value::Bool(false))
        );
        assert!(evaluate("true || (1 < \"a\")", &context()).is_ok_and(|v| v == Value::Bool(true)));
        assert!(evaluate("true && (1 < \"a\")", &context()).is_err());
        for text in [
            "9223372036854775807 + 1",
            "0 - 9223372036854775807 - 2",
            "-(-9223372036854775807 - 1)",
        ] {
            assert!(evaluate(text, &context()).is_err(), "{text:?} overflows");
        }
        assert!(evaluate("\"abc\".size(1)", &context()).is_err());
        assert!(evaluate("\"abc\".startsWith(\"a\", \"b\")", &context()).is_err());
        assert!(evaluate("releases.exists(r, r.bump == \"minor\", 1)", &context()).is_err());
        assert!(evaluate("releases.all(r, r.nope == 1)", &context()).is_err());
    }

    #[test]
    fn runaway_expressions_refuse_instead_of_exhausting_the_stack() {
        let deep = format!("{}true{}", "(".repeat(200), ")".repeat(200));
        assert!(validate(&deep).is_err(), "200 nested parens refuse");
        let bangs = format!("{}true", "!".repeat(500));
        assert!(validate(&bangs).is_err(), "500 `!` refuse");
        let chain = "true".to_owned() + &" && true".repeat(500);
        assert!(validate(&chain).is_err(), "a 500-term chain refuses");
        let ok = "releases.exists(r, r.bump_level >= 2 && r.package.startsWith(\"core-\"))";
        assert!(
            validate(ok).is_ok(),
            "a realistic expression stays under the caps"
        );
    }

    #[test]
    fn lists_maps_and_quantifiers_evaluate() {
        assert!(truth("releases.size() == 2"));
        assert!(truth("packages.contains(\"core\")"));
        assert!(truth("releases.exists(r, r.bump == \"minor\")"));
        assert!(!truth("releases.all(r, r.bump == \"minor\")"));
        assert!(truth("releases.all(r, r.bump_level >= 1)"));
        assert!(truth("packages.exists(p, p.startsWith(\"@scope/\"))"));
        assert!(truth("\"core\" in packages"));
        assert!(truth("releases.exists(r, \"core\" == r.package)"));
        assert!(truth("[1, 2] == [1, 2]"));
        assert!(truth("{\"a\": 1}.a == 1"));
    }

    #[test]
    fn string_methods_use_the_shared_glob_grammar() {
        assert!(truth("packages.exists(p, p.matches(\"core-*\"))"));
        assert!(truth("packages.exists(p, p.matches(\"*\"))"));
        assert!(truth("\"hello\".startsWith(\"he\")"));
        assert!(truth("\"hello\".endsWith(\"lo\")"));
        assert!(truth("\"hello\".contains(\"ell\")"));
        assert!(truth("\"hello\".size() == 5"));
    }

    #[test]
    fn syntax_and_type_errors_are_refused() {
        for text in [
            "1 +",
            "unknown(",
            "a ==",
            "\"unterminated",
            "1 = 2",
            "releases.exists(r)",
            "ts(1)",
            "true && 1",
            "1 < \"a\"",
            "nope",
            "releases.exists(1, true)",
        ] {
            assert!(
                evaluate(text, &context()).is_err(),
                "{text:?} should fail to evaluate"
            );
        }
        assert!(validate("releases.all(r, r.bump_level >= 1)").is_ok());
        assert!(validate("releases.all(r,").is_err());
    }
}
