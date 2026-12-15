//! Safe arithmetic/logic expression language for user-authored logic and
//! component snippets. Hand-written tokenizer + Pratt parser + tree-walking
//! evaluator — nothing here can touch anything beyond the scope the caller
//! passes in.
//!
//! Supported syntax:
//! ```text
//! literals:     12  1.5e-3  'nodeId'  "nodeId"
//! identifiers:  t  node  branch  solid  reg  params  (scope-provided)
//! arithmetic:   + - * / % ^   (unary - + !; ^ is right-associative and
//!               binds tighter than unary minus, so -2^2 = -(2^2) = -4)
//! comparisons:  < <= > >= == !=
//! logic:        && || !  (short-circuiting; return booleans; truthiness:
//!               nonzero number, nonempty string, boolean)
//! ternary:      cond ? a : b
//! calls:        f(a, b)           — builtins or scope-provided functions
//! property:     node('n1').P      — own properties of scope objects only;
//!               __proto__/constructor/prototype are blocked
//! ```
//!
//! Builtin functions: `min max abs sqrt exp log sin cos tanh clamp(x,lo,hi)
//! smoothstep(e0,e1,x)`. Constant `pi`.
//!
//! All errors are [`ExpressionError`] with a [`ExpressionPhase`] of `Parse` or
//! `Evaluate` and (for parse errors) a character position `pos` into the
//! source — a count of Unicode scalar values, which equals the TS's UTF-16
//! offset for every character in the Basic Multilingual Plane.
//!
//! # Values and scopes (Rust form of the JS dynamic scope)
//!
//! The TS evaluates over arbitrary JS values. Here a [`Value`] is a number,
//! string, boolean, `null`/`undefined`, a scope [`ExprObject`] (property
//! lookup by name, own properties only) or a callable ([`Value::func`]).
//! Numbers are plain `f64`: the expression language has no dual path. A scope
//! is any [`ExprObject`]; [`Scope`] is the ready-made map-backed one.
//! `ExprObject::get` may compute its value lazily (a JS getter), which is how
//! the DAG evaluator's "each distinct identifier is read once per evaluation"
//! guarantee is observable.
//!
//! Own properties of JS function objects (`f.name`, `f.length`) are not
//! exposed: any property read on a callable is "Unknown property".
//!
//! # Shared-subexpression evaluator
//!
//! Machine-generated expressions (e.g. a fitted boiling-curve correlation
//! pasted as a custom h) repeat the same subtrees massively: the 1 MB
//! chilldown h-expression that motivated this is a 143 573-node tree with
//! only 1 388 DISTINCT subtrees (`log(clamp(P, …))` appears hundreds of times
//! inside nested Horner polynomials), so a plain tree walk re-evaluates each
//! distinct subtree ~100× per call.
//!
//! [`compile_expression`] therefore hash-conses the AST into a DAG and
//! evaluates that, memoizing each node's value for the duration of ONE
//! evaluation. The result is bit-identical to [`evaluate_ast`]: every node is
//! evaluated with exactly the same operations in the same order the first time
//! it is reached, and a memoized node is only ever reused where the tree walk
//! would have re-evaluated a structurally identical subtree under the same
//! scope, which yields the same value because:
//!   - only "pure" nodes are memoized — no call to a non-builtin (scope-
//!     provided) function anywhere inside them. Builtin names resolve to
//!     the builtins before the scope, and every builtin is a pure function of
//!     its arguments.
//!   - the memo is invalidated (epoch bump) after EVERY non-builtin call
//!     returns, so even a scope function that mutated scope state could not
//!     make a later read see a stale memoized value.
//!   - an error ends the evaluation (nothing is caught inside the evaluator),
//!     so failures are never memoized; short-circuit `&&` / `||` and `?:`
//!     still evaluate only the branch the tree walk would.
//!
//! Port note: the memo lives in each evaluation (allocated per call) instead
//! of in the compiled object. The TS reused one memo and bumped an epoch per
//! evaluation, so no memoized value ever survived into another evaluation
//! anyway; a per-call memo gives the same results, makes reentrant evaluation
//! (a scope function evaluating the same compiled expression) trivially safe
//! and keeps `CompiledExpression` `Send + Sync`.

use crate::js_compat::{js_clamp, js_max_all, js_min_all, js_number_to_string, js_pow};
use crate::math;
use std::collections::HashMap;
use std::fmt;
use std::sync::{Arc, OnceLock};

/* ------------------------------------------------------------------ */
/* Errors                                                              */
/* ------------------------------------------------------------------ */

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExpressionPhase {
    Parse,
    Evaluate,
}

impl ExpressionPhase {
    pub fn as_str(self) -> &'static str {
        match self {
            ExpressionPhase::Parse => "parse",
            ExpressionPhase::Evaluate => "evaluate",
        }
    }
}

/// Parse or evaluation failure. `message` is the full text including the
/// `" (at N)"` suffix when `pos` is set, exactly as the TS `Error.message`.
#[derive(Clone, Debug, PartialEq, thiserror::Error)]
#[error("{message}")]
pub struct ExpressionError {
    pub phase: ExpressionPhase,
    pub message: String,
    pub pos: Option<usize>,
}

impl ExpressionError {
    pub fn new(phase: ExpressionPhase, message: impl Into<String>, pos: Option<usize>) -> Self {
        let message = message.into();
        let message = match pos {
            Some(p) => format!("{message} (at {p})"),
            None => message,
        };
        ExpressionError {
            phase,
            message,
            pos,
        }
    }

    pub fn parse(message: impl Into<String>, pos: Option<usize>) -> Self {
        Self::new(ExpressionPhase::Parse, message, pos)
    }

    /// Evaluation error; scope functions use this to fail an evaluation.
    pub fn evaluate(message: impl Into<String>) -> Self {
        Self::new(ExpressionPhase::Evaluate, message, None)
    }
}

/* ------------------------------------------------------------------ */
/* Values and scopes                                                   */
/* ------------------------------------------------------------------ */

/// Property lookup on a scope or a scope-provided object: OWN properties only.
/// Returning `None` means "no such property".
pub trait ExprObject: Send + Sync {
    fn get(&self, name: &str) -> Option<Value>;

    /// Property read that may FAIL, for objects whose JS counterpart has a
    /// throwing getter (e.g. `param_bindings` static views: a bound field
    /// that is not a finite number). `Ok(None)` is "no such property". The
    /// evaluator reads object properties through this method; the default
    /// forwards to [`ExprObject::get`].
    fn try_get(&self, name: &str) -> Result<Option<Value>, ExpressionError> {
        Ok(self.get(name))
    }
}

/// The empty scope.
impl ExprObject for () {
    fn get(&self, _name: &str) -> Option<Value> {
        None
    }
}

impl ExprObject for HashMap<String, Value> {
    fn get(&self, name: &str) -> Option<Value> {
        HashMap::get(self, name).cloned()
    }
}

/// Callable scope value. Missing arguments are not padded (unlike JS, which
/// passes `undefined`): check `args.len()`.
pub type ExprFn = dyn Fn(&[Value]) -> Result<Value, ExpressionError> + Send + Sync;

/// A map-backed scope / object.
#[derive(Clone, Debug, Default)]
pub struct Scope(HashMap<String, Value>);

impl Scope {
    pub fn new() -> Self {
        Self::default()
    }

    /// Builder-style insert.
    pub fn with(mut self, name: impl Into<String>, value: impl Into<Value>) -> Self {
        self.0.insert(name.into(), value.into());
        self
    }

    pub fn set(&mut self, name: impl Into<String>, value: impl Into<Value>) {
        self.0.insert(name.into(), value.into());
    }

    /// Wrap as an object value (for nested `obj.prop` access).
    pub fn into_value(self) -> Value {
        Value::Object(Arc::new(self))
    }
}

impl ExprObject for Scope {
    fn get(&self, name: &str) -> Option<Value> {
        self.0.get(name).cloned()
    }
}

/// The builtin functions (named in [`expression_builtin_names`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Builtin {
    Min,
    Max,
    Abs,
    Sqrt,
    Exp,
    Log,
    Sin,
    Cos,
    Tanh,
    Clamp,
    Smoothstep,
}

/// A dynamically-typed expression value.
#[derive(Clone)]
pub enum Value {
    Undefined,
    Null,
    Number(f64),
    String(Arc<str>),
    Bool(bool),
    Object(Arc<dyn ExprObject>),
    Function(Arc<ExprFn>),
    Builtin(Builtin),
}

impl fmt::Debug for Value {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Value::Undefined => f.write_str("undefined"),
            Value::Null => f.write_str("null"),
            Value::Number(n) => write!(f, "{n:?}"),
            Value::String(s) => write!(f, "{s:?}"),
            Value::Bool(b) => write!(f, "{b}"),
            Value::Object(_) => f.write_str("[object]"),
            Value::Function(_) => f.write_str("[function]"),
            Value::Builtin(b) => write!(f, "[builtin {b:?}]"),
        }
    }
}

impl Value {
    /// A scope function.
    pub fn func<F>(f: F) -> Value
    where
        F: Fn(&[Value]) -> Result<Value, ExpressionError> + Send + Sync + 'static,
    {
        Value::Function(Arc::new(f))
    }

    /// A scope object.
    pub fn object<O: ExprObject + 'static>(o: O) -> Value {
        Value::Object(Arc::new(o))
    }

    /// JS `typeof` (with `null` as `"object"`).
    fn type_of(&self) -> &'static str {
        match self {
            Value::Undefined => "undefined",
            Value::Null | Value::Object(_) => "object",
            Value::Number(_) => "number",
            Value::String(_) => "string",
            Value::Bool(_) => "boolean",
            Value::Function(_) | Value::Builtin(_) => "function",
        }
    }

    /// JS `===`.
    pub fn strict_equals(&self, other: &Value) -> bool {
        match (self, other) {
            (Value::Undefined, Value::Undefined) | (Value::Null, Value::Null) => true,
            (Value::Number(a), Value::Number(b)) => a == b,
            (Value::String(a), Value::String(b)) => a == b,
            (Value::Bool(a), Value::Bool(b)) => a == b,
            (Value::Object(a), Value::Object(b)) => {
                Arc::as_ptr(a).cast::<()>() == Arc::as_ptr(b).cast::<()>()
            }
            (Value::Function(a), Value::Function(b)) => {
                Arc::as_ptr(a).cast::<()>() == Arc::as_ptr(b).cast::<()>()
            }
            (Value::Builtin(a), Value::Builtin(b)) => a == b,
            _ => false,
        }
    }

    /// Truthiness as the language defines it (functions/objects/null are false).
    pub fn truthy(&self) -> bool {
        match self {
            Value::Bool(b) => *b,
            Value::Number(n) => *n != 0.0,
            Value::String(s) => !s.is_empty(),
            _ => false,
        }
    }

    pub fn as_number(&self) -> Option<f64> {
        match self {
            Value::Number(n) => Some(*n),
            _ => None,
        }
    }

    /// Diagnostic rendering used in error messages.
    pub fn describe(&self) -> String {
        match self {
            Value::Number(n) => js_number_to_string(*n),
            Value::String(s) => format!("string \"{s}\""),
            Value::Bool(b) => b.to_string(),
            Value::Function(_) | Value::Builtin(_) => "a function".to_string(),
            Value::Null => "null".to_string(),
            Value::Undefined => "undefined".to_string(),
            Value::Object(_) => "an object".to_string(),
        }
    }
}

/// `===` semantics (so `NaN != NaN`); not reflexive for NaN.
impl PartialEq for Value {
    fn eq(&self, other: &Value) -> bool {
        self.strict_equals(other)
    }
}

impl From<f64> for Value {
    fn from(n: f64) -> Value {
        Value::Number(n)
    }
}
impl From<i32> for Value {
    fn from(n: i32) -> Value {
        Value::Number(f64::from(n))
    }
}
impl From<bool> for Value {
    fn from(b: bool) -> Value {
        Value::Bool(b)
    }
}
impl From<&str> for Value {
    fn from(s: &str) -> Value {
        Value::String(Arc::from(s))
    }
}
impl From<String> for Value {
    fn from(s: String) -> Value {
        Value::String(Arc::from(s))
    }
}

/// The value type of a successful [`CompiledExpression::evaluate`].
#[derive(Clone, Debug, PartialEq)]
pub enum ExprValue {
    Number(f64),
    String(String),
    Bool(bool),
}

/* ------------------------------------------------------------------ */
/* AST                                                                 */
/* ------------------------------------------------------------------ */

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum BinaryOp {
    Add,
    Sub,
    Mul,
    Div,
    Rem,
    Pow,
    Lt,
    Le,
    Gt,
    Ge,
    Eq,
    Ne,
    And,
    Or,
}

impl BinaryOp {
    pub fn as_str(self) -> &'static str {
        match self {
            BinaryOp::Add => "+",
            BinaryOp::Sub => "-",
            BinaryOp::Mul => "*",
            BinaryOp::Div => "/",
            BinaryOp::Rem => "%",
            BinaryOp::Pow => "^",
            BinaryOp::Lt => "<",
            BinaryOp::Le => "<=",
            BinaryOp::Gt => ">",
            BinaryOp::Ge => ">=",
            BinaryOp::Eq => "==",
            BinaryOp::Ne => "!=",
            BinaryOp::And => "&&",
            BinaryOp::Or => "||",
        }
    }

    fn from_token(s: &str) -> Option<BinaryOp> {
        Some(match s {
            "+" => BinaryOp::Add,
            "-" => BinaryOp::Sub,
            "*" => BinaryOp::Mul,
            "/" => BinaryOp::Div,
            "%" => BinaryOp::Rem,
            "^" => BinaryOp::Pow,
            "<" => BinaryOp::Lt,
            "<=" => BinaryOp::Le,
            ">" => BinaryOp::Gt,
            ">=" => BinaryOp::Ge,
            "==" => BinaryOp::Eq,
            "!=" => BinaryOp::Ne,
            "&&" => BinaryOp::And,
            "||" => BinaryOp::Or,
            _ => return None,
        })
    }

    /// Left binding power of the infix operator.
    fn binding_power(self) -> u8 {
        match self {
            BinaryOp::Or => 20,
            BinaryOp::And => 30,
            BinaryOp::Eq | BinaryOp::Ne => 40,
            BinaryOp::Lt | BinaryOp::Le | BinaryOp::Gt | BinaryOp::Ge => 50,
            BinaryOp::Add | BinaryOp::Sub => 60,
            BinaryOp::Mul | BinaryOp::Div | BinaryOp::Rem => 70,
            BinaryOp::Pow => 80,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum UnaryOp {
    Neg,
    Plus,
    Not,
}

impl UnaryOp {
    pub fn as_str(self) -> &'static str {
        match self {
            UnaryOp::Neg => "-",
            UnaryOp::Plus => "+",
            UnaryOp::Not => "!",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum ExprNode {
    Num(f64),
    Str(String),
    Ident(String),
    Unary {
        op: UnaryOp,
        arg: Box<ExprNode>,
    },
    Binary {
        op: BinaryOp,
        left: Box<ExprNode>,
        right: Box<ExprNode>,
    },
    Cond {
        cond: Box<ExprNode>,
        then: Box<ExprNode>,
        else_: Box<ExprNode>,
    },
    Call {
        callee: Box<ExprNode>,
        args: Vec<ExprNode>,
    },
    Prop {
        object: Box<ExprNode>,
        name: String,
    },
}

/* ------------------------------------------------------------------ */
/* Tokenizer                                                           */
/* ------------------------------------------------------------------ */

#[derive(Clone, Debug)]
enum TokenKind {
    Num(f64),
    Str(String),
    Ident(String),
    Op(&'static str),
    Eof,
}

#[derive(Clone, Debug)]
struct Token {
    kind: TokenKind,
    pos: usize,
}

const OPS: [&str; 21] = [
    "&&", "||", "==", "!=", "<=", ">=", "<", ">", "+", "-", "*", "/", "%", "^", "!", "?", ":", "(",
    ")", ",", ".",
];

fn is_digit(c: char) -> bool {
    c.is_ascii_digit()
}

fn is_ident_start(c: char) -> bool {
    c.is_ascii_alphabetic() || c == '_' || c == '$'
}

fn is_ident_char(c: char) -> bool {
    is_ident_start(c) || is_digit(c)
}

fn starts_with_at(src: &[char], i: usize, op: &str) -> bool {
    op.chars()
        .enumerate()
        .all(|(k, oc)| src.get(i + k) == Some(&oc))
}

fn tokenize(src: &[char]) -> Result<Vec<Token>, ExpressionError> {
    let n = src.len();
    let mut tokens: Vec<Token> = Vec::new();
    let mut i = 0;
    while i < n {
        let c = src[i];
        if c == ' ' || c == '\t' || c == '\n' || c == '\r' {
            i += 1;
            continue;
        }
        // Number: digits with optional . and exponent, or leading .digits
        if is_digit(c) || (c == '.' && i + 1 < n && is_digit(src[i + 1])) {
            let start = i;
            while i < n && is_digit(src[i]) {
                i += 1;
            }
            if i < n && src[i] == '.' {
                i += 1;
                while i < n && is_digit(src[i]) {
                    i += 1;
                }
            }
            if i < n && (src[i] == 'e' || src[i] == 'E') {
                let mut j = i + 1;
                if j < n && (src[j] == '+' || src[j] == '-') {
                    j += 1;
                }
                if j < n && is_digit(src[j]) {
                    i = j;
                    while i < n && is_digit(src[i]) {
                        i += 1;
                    }
                }
            }
            let text: String = src[start..i].iter().collect();
            let value: f64 = text.parse().unwrap_or(f64::NAN);
            if !value.is_finite() {
                return Err(ExpressionError::parse(
                    format!("Invalid number literal \"{text}\""),
                    Some(start),
                ));
            }
            tokens.push(Token {
                kind: TokenKind::Num(value),
                pos: start,
            });
            continue;
        }
        // String literal
        if c == '\'' || c == '"' {
            let start = i;
            let quote = c;
            i += 1;
            let mut out = String::new();
            while i < n && src[i] != quote {
                if src[i] == '\\' && i + 1 < n {
                    let esc = src[i + 1];
                    match esc {
                        'n' => out.push('\n'),
                        't' => out.push('\t'),
                        other => out.push(other), // \' \" \\ and any other char literally
                    }
                    i += 2;
                } else {
                    out.push(src[i]);
                    i += 1;
                }
            }
            if i >= n {
                return Err(ExpressionError::parse(
                    "Unterminated string literal",
                    Some(start),
                ));
            }
            i += 1; // closing quote
            tokens.push(Token {
                kind: TokenKind::Str(out),
                pos: start,
            });
            continue;
        }
        // Identifier
        if is_ident_start(c) {
            let start = i;
            while i < n && is_ident_char(src[i]) {
                i += 1;
            }
            tokens.push(Token {
                kind: TokenKind::Ident(src[start..i].iter().collect()),
                pos: start,
            });
            continue;
        }
        // Operator (longest match first)
        let Some(matched) = OPS.iter().find(|op| starts_with_at(src, i, op)) else {
            return Err(ExpressionError::parse(
                format!("Unexpected character \"{c}\""),
                Some(i),
            ));
        };
        tokens.push(Token {
            kind: TokenKind::Op(matched),
            pos: i,
        });
        i += matched.len();
    }
    tokens.push(Token {
        kind: TokenKind::Eof,
        pos: n,
    });
    Ok(tokens)
}

/* ------------------------------------------------------------------ */
/* Parser (Pratt)                                                      */
/* ------------------------------------------------------------------ */

/// Binding power of the ternary `?:` (right-associative).
const TERNARY_BP: u8 = 10;
/// Binding power of postfix call/property.
const POSTFIX_BP: u8 = 100;

struct Parser {
    tokens: Vec<Token>,
    index: usize,
}

impl Parser {
    fn peek(&self) -> &Token {
        // The token list always ends with Eof and `next` never advances past it.
        &self.tokens[self.index.min(self.tokens.len() - 1)]
    }

    fn next(&mut self) -> Token {
        let tok = self.peek().clone();
        if self.index < self.tokens.len() - 1 {
            self.index += 1;
        }
        tok
    }

    fn peek_is_op(&self, value: &str) -> bool {
        matches!(&self.peek().kind, TokenKind::Op(v) if *v == value)
    }

    fn expect_op(&mut self, value: &str) -> Result<(), ExpressionError> {
        let tok = self.next();
        match tok.kind {
            TokenKind::Op(v) if v == value => Ok(()),
            _ => Err(ExpressionError::parse(
                format!("Expected \"{value}\""),
                Some(tok.pos),
            )),
        }
    }

    fn parse_primary(&mut self) -> Result<ExprNode, ExpressionError> {
        let tok = self.next();
        match tok.kind {
            TokenKind::Num(v) => return Ok(ExprNode::Num(v)),
            TokenKind::Str(v) => return Ok(ExprNode::Str(v)),
            TokenKind::Ident(v) => return Ok(ExprNode::Ident(v)),
            TokenKind::Op("(") => {
                let inner = self.parse_expr(0)?;
                self.expect_op(")")?;
                return Ok(inner);
            }
            TokenKind::Op(op @ ("-" | "+" | "!")) => {
                // Unary binds LOOSER than '^' (rbp 75 < 80) so -2^2 = -(2^2).
                let arg = Box::new(self.parse_expr(75)?);
                let op = match op {
                    "-" => UnaryOp::Neg,
                    "+" => UnaryOp::Plus,
                    _ => UnaryOp::Not,
                };
                return Ok(ExprNode::Unary { op, arg });
            }
            _ => {}
        }
        Err(ExpressionError::parse("Expected a value", Some(tok.pos)))
    }

    fn parse_expr(&mut self, min_bp: u8) -> Result<ExprNode, ExpressionError> {
        let mut left = self.parse_primary()?;
        while let TokenKind::Op(op) = self.peek().kind {
            // Postfix: call and property access
            if op == "(" && POSTFIX_BP > min_bp {
                self.next();
                let mut args: Vec<ExprNode> = Vec::new();
                if !self.peek_is_op(")") {
                    args.push(self.parse_expr(0)?);
                    while self.peek_is_op(",") {
                        self.next();
                        args.push(self.parse_expr(0)?);
                    }
                }
                self.expect_op(")")?;
                left = ExprNode::Call {
                    callee: Box::new(left),
                    args,
                };
                continue;
            }
            if op == "." && POSTFIX_BP > min_bp {
                self.next();
                let name = self.next();
                let TokenKind::Ident(name_text) = name.kind else {
                    return Err(ExpressionError::parse(
                        "Expected a property name after \".\"",
                        Some(name.pos),
                    ));
                };
                left = ExprNode::Prop {
                    object: Box::new(left),
                    name: name_text,
                };
                continue;
            }

            // Ternary
            if op == "?" && TERNARY_BP >= min_bp {
                self.next();
                let then_branch = self.parse_expr(0)?;
                self.expect_op(":")?;
                let else_branch = self.parse_expr(TERNARY_BP - 1)?;
                left = ExprNode::Cond {
                    cond: Box::new(left),
                    then: Box::new(then_branch),
                    else_: Box::new(else_branch),
                };
                continue;
            }

            // Infix
            let Some(bop) = BinaryOp::from_token(op) else {
                break;
            };
            let bp = bop.binding_power();
            if bp < min_bp {
                break;
            }
            self.next();
            // '^' is right-associative: recurse with bp (not bp+1).
            let right = self.parse_expr(if bop == BinaryOp::Pow { bp } else { bp + 1 })?;
            left = ExprNode::Binary {
                op: bop,
                left: Box::new(left),
                right: Box::new(right),
            };
        }
        Ok(left)
    }
}

/// Parse `source` into an AST. Fails with a `Parse` [`ExpressionError`].
pub fn parse_expression(source: &str) -> Result<ExprNode, ExpressionError> {
    let chars: Vec<char> = source.chars().collect();
    let tokens = tokenize(&chars)?;
    let mut parser = Parser { tokens, index: 0 };
    let ast = parser.parse_expr(0)?;
    let end = parser.peek();
    if !matches!(end.kind, TokenKind::Eof) {
        return Err(ExpressionError::parse(
            "Unexpected trailing input",
            Some(end.pos),
        ));
    }
    Ok(ast)
}

/* ------------------------------------------------------------------ */
/* Evaluator                                                           */
/* ------------------------------------------------------------------ */

fn is_blocked_prop(name: &str) -> bool {
    matches!(name, "__proto__" | "constructor" | "prototype")
}

fn to_number(v: &Value, what: &str) -> Result<f64, ExpressionError> {
    match v {
        Value::Number(n) => Ok(*n),
        _ => Err(ExpressionError::evaluate(format!(
            "{what} requires numbers (got {})",
            v.describe()
        ))),
    }
}

/// Builtin lookup by name (functions and the constant `pi`).
fn builtin_value(name: &str) -> Option<Value> {
    Some(match name {
        "min" => Value::Builtin(Builtin::Min),
        "max" => Value::Builtin(Builtin::Max),
        "abs" => Value::Builtin(Builtin::Abs),
        "sqrt" => Value::Builtin(Builtin::Sqrt),
        "exp" => Value::Builtin(Builtin::Exp),
        "log" => Value::Builtin(Builtin::Log),
        "sin" => Value::Builtin(Builtin::Sin),
        "cos" => Value::Builtin(Builtin::Cos),
        "tanh" => Value::Builtin(Builtin::Tanh),
        "clamp" => Value::Builtin(Builtin::Clamp),
        "smoothstep" => Value::Builtin(Builtin::Smoothstep),
        "pi" => Value::Number(std::f64::consts::PI),
        _ => return None,
    })
}

fn is_builtin_name(name: &str) -> bool {
    builtin_value(name).is_some()
}

/// Names of the builtin functions/constants (for docs/UI introspection), in
/// declaration order.
pub fn expression_builtin_names() -> Vec<&'static str> {
    vec![
        "min",
        "max",
        "abs",
        "sqrt",
        "exp",
        "log",
        "sin",
        "cos",
        "tanh",
        "clamp",
        "smoothstep",
        "pi",
    ]
}

fn arg(args: &[Value], i: usize) -> &Value {
    args.get(i).unwrap_or(&Value::Undefined)
}

fn call_builtin(b: Builtin, args: &[Value]) -> Result<Value, ExpressionError> {
    let fn1 = |f: fn(f64) -> f64| -> Result<Value, ExpressionError> {
        Ok(Value::Number(f(to_number(
            arg(args, 0),
            "builtin argument",
        )?)))
    };
    match b {
        Builtin::Min => {
            let nums = args
                .iter()
                .map(|a| to_number(a, "min"))
                .collect::<Result<Vec<_>, _>>()?;
            Ok(Value::Number(js_min_all(nums)))
        }
        Builtin::Max => {
            let nums = args
                .iter()
                .map(|a| to_number(a, "max"))
                .collect::<Result<Vec<_>, _>>()?;
            Ok(Value::Number(js_max_all(nums)))
        }
        Builtin::Abs => fn1(f64::abs),
        Builtin::Sqrt => fn1(f64::sqrt),
        Builtin::Exp => fn1(math::exp),
        Builtin::Log => fn1(math::ln),
        Builtin::Sin => fn1(math::sin),
        Builtin::Cos => fn1(math::cos),
        Builtin::Tanh => fn1(math::tanh),
        Builtin::Clamp => {
            let xv = to_number(arg(args, 0), "clamp")?;
            let lo = to_number(arg(args, 1), "clamp")?;
            let hi = to_number(arg(args, 2), "clamp")?;
            Ok(Value::Number(js_clamp(xv, lo, hi)))
        }
        Builtin::Smoothstep => {
            let e0 = to_number(arg(args, 0), "smoothstep")?;
            let e1 = to_number(arg(args, 1), "smoothstep")?;
            let xv = to_number(arg(args, 2), "smoothstep")?;
            if e1 == e0 {
                return Ok(Value::Number(if xv < e0 { 0.0 } else { 1.0 }));
            }
            let t = js_clamp((xv - e0) / (e1 - e0), 0.0, 1.0);
            Ok(Value::Number(t * t * (3.0 - 2.0 * t)))
        }
    }
}

fn eval_binary(op: BinaryOp, left: &Value, right: &Value) -> Result<Value, ExpressionError> {
    match op {
        BinaryOp::And => return Ok(Value::Bool(left.truthy() && right.truthy())),
        BinaryOp::Or => return Ok(Value::Bool(left.truthy() || right.truthy())),
        BinaryOp::Eq => {
            return Ok(Value::Bool(
                left.type_of() == right.type_of() && left.strict_equals(right),
            ));
        }
        BinaryOp::Ne => {
            return Ok(Value::Bool(
                left.type_of() != right.type_of() || !left.strict_equals(right),
            ));
        }
        _ => {}
    }
    let what = format!("operator \"{}\"", op.as_str());
    let a = to_number(left, &what)?;
    let b = to_number(right, &what)?;
    Ok(match op {
        BinaryOp::Add => Value::Number(a + b),
        BinaryOp::Sub => Value::Number(a - b),
        BinaryOp::Mul => Value::Number(a * b),
        BinaryOp::Div => Value::Number(a / b),
        // Rust `%` on f64 is C fmod, identical to JS `%`.
        BinaryOp::Rem => Value::Number(a % b),
        BinaryOp::Pow => Value::Number(js_pow(a, b)),
        BinaryOp::Lt => Value::Bool(a < b),
        BinaryOp::Le => Value::Bool(a <= b),
        BinaryOp::Gt => Value::Bool(a > b),
        BinaryOp::Ge => Value::Bool(a >= b),
        BinaryOp::And | BinaryOp::Or | BinaryOp::Eq | BinaryOp::Ne => {
            unreachable!("handled above")
        }
    })
}

fn eval_unary(op: UnaryOp, v: &Value) -> Result<Value, ExpressionError> {
    if op == UnaryOp::Not {
        return Ok(Value::Bool(!v.truthy()));
    }
    let n = to_number(v, &format!("unary \"{}\"", op.as_str()))?;
    Ok(Value::Number(if op == UnaryOp::Neg { -n } else { n }))
}

fn lookup_ident(name: &str, scope: &dyn ExprObject) -> Result<Value, ExpressionError> {
    if let Some(b) = builtin_value(name) {
        return Ok(b);
    }
    scope
        .get(name)
        .ok_or_else(|| ExpressionError::evaluate(format!("Unknown identifier \"{name}\"")))
}

fn read_property(obj: &Value, name: &str) -> Result<Value, ExpressionError> {
    if is_blocked_prop(name) {
        return Err(ExpressionError::evaluate(format!(
            "Property \"{name}\" is not allowed"
        )));
    }
    match obj {
        Value::Object(o) => {
            // OWN properties only: inherited members (toString, hasOwnProperty,
            // valueOf, …) are not reachable from expressions.
            o.try_get(name)?
                .ok_or_else(|| ExpressionError::evaluate(format!("Unknown property \"{name}\"")))
        }
        Value::Function(_) | Value::Builtin(_) => Err(ExpressionError::evaluate(format!(
            "Unknown property \"{name}\""
        ))),
        other => Err(ExpressionError::evaluate(format!(
            "Cannot read property \"{name}\" of {}",
            other.describe()
        ))),
    }
}

fn call_value(callee: &Value, args: &[Value]) -> Result<Value, ExpressionError> {
    match callee {
        Value::Builtin(b) => call_builtin(*b, args),
        Value::Function(f) => f(args),
        other => Err(ExpressionError::evaluate(format!(
            "Attempted to call {}",
            other.describe()
        ))),
    }
}

fn callee_is_callable(v: &Value) -> bool {
    matches!(v, Value::Function(_) | Value::Builtin(_))
}

fn eval_node(node: &ExprNode, scope: &dyn ExprObject) -> Result<Value, ExpressionError> {
    match node {
        ExprNode::Num(v) => Ok(Value::Number(*v)),
        ExprNode::Str(s) => Ok(Value::String(Arc::from(s.as_str()))),
        ExprNode::Ident(name) => lookup_ident(name, scope),
        ExprNode::Unary { op, arg } => {
            let v = eval_node(arg, scope)?;
            eval_unary(*op, &v)
        }
        ExprNode::Binary { op, left, right } => {
            // '&&' / '||' SHORT-CIRCUIT: the right side is not evaluated (and so
            // cannot fail — e.g. unknown identifiers, bad property reads) when
            // the left side already decides the result.
            if *op == BinaryOp::And {
                let l = eval_node(left, scope)?;
                return Ok(Value::Bool(if l.truthy() {
                    eval_node(right, scope)?.truthy()
                } else {
                    false
                }));
            }
            if *op == BinaryOp::Or {
                let l = eval_node(left, scope)?;
                return Ok(Value::Bool(if l.truthy() {
                    true
                } else {
                    eval_node(right, scope)?.truthy()
                }));
            }
            let l = eval_node(left, scope)?;
            let r = eval_node(right, scope)?;
            eval_binary(*op, &l, &r)
        }
        ExprNode::Cond { cond, then, else_ } => {
            if eval_node(cond, scope)?.truthy() {
                eval_node(then, scope)
            } else {
                eval_node(else_, scope)
            }
        }
        ExprNode::Prop { object, name } => {
            let obj = eval_node(object, scope)?;
            read_property(&obj, name)
        }
        ExprNode::Call { callee, args } => {
            let c = eval_node(callee, scope)?;
            if !callee_is_callable(&c) {
                return Err(ExpressionError::evaluate(format!(
                    "Attempted to call {}",
                    c.describe()
                )));
            }
            let argv = args
                .iter()
                .map(|a| eval_node(a, scope))
                .collect::<Result<Vec<_>, _>>()?;
            call_value(&c, &argv)
        }
    }
}

/// Reference tree-walk evaluation of a parsed AST (no subexpression sharing).
/// [`CompiledExpression`] evaluates through the memoized DAG instead
/// (bit-identical results); this stays public as the semantic reference for
/// tests.
pub fn evaluate_ast(ast: &ExprNode, scope: &dyn ExprObject) -> Result<Value, ExpressionError> {
    eval_node(ast, scope)
}

/* ------------------------------------------------------------------ */
/* Shared-subexpression evaluator                                      */
/* ------------------------------------------------------------------ */

#[derive(Clone, Debug)]
enum DagKind {
    Num(f64),
    Str(Arc<str>),
    Ident(String),
    Unary {
        op: UnaryOp,
        arg: usize,
    },
    Binary {
        op: BinaryOp,
        left: usize,
        right: usize,
    },
    Cond {
        cond: usize,
        then: usize,
        else_: usize,
    },
    Call {
        callee: usize,
        args: Vec<usize>,
        /// Callee is a builtin name (resolved before scope) — pure call.
        builtin_callee: bool,
    },
    Prop {
        object: usize,
        name: String,
    },
}

#[derive(Clone, Debug)]
struct DagNode {
    pure: bool,
    kind: DagKind,
}

/// Structural key of a node, in terms of already-interned child ids.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
enum DagKey {
    Num(u64),
    Str(String),
    Ident(String),
    Unary(UnaryOp, usize),
    Binary(BinaryOp, usize, usize),
    Cond(usize, usize, usize),
    Call(usize, Vec<usize>),
    Prop(usize, String),
}

/// Hash-consed DAG; node ids are indices (children precede parents).
#[derive(Debug)]
struct Dag {
    nodes: Vec<DagNode>,
    root: usize,
}

fn ast_children(n: &ExprNode) -> Vec<&ExprNode> {
    match n {
        ExprNode::Unary { arg, .. } => vec![arg],
        ExprNode::Binary { left, right, .. } => vec![left, right],
        ExprNode::Cond { cond, then, else_ } => vec![cond, then, else_],
        ExprNode::Call { callee, args } => {
            let mut v: Vec<&ExprNode> = vec![callee];
            v.extend(args.iter());
            v
        }
        ExprNode::Prop { object, .. } => vec![object],
        _ => Vec::new(),
    }
}

/// Hash-cons `ast` into a DAG of structurally distinct subtrees.
fn build_dag(ast: &ExprNode) -> Dag {
    let mut interned: HashMap<DagKey, usize> = HashMap::new();
    let mut nodes: Vec<DagNode> = Vec::new();
    // Node identity (address) -> DAG id. Iterative post-order: generated
    // expressions can nest deeply.
    let mut out: HashMap<*const ExprNode, usize> = HashMap::new();
    let mut stack: Vec<(&ExprNode, bool)> = vec![(ast, false)];
    while let Some((n, expanded)) = stack.pop() {
        let addr = n as *const ExprNode;
        if out.contains_key(&addr) {
            continue;
        }
        if !expanded {
            stack.push((n, true));
            for c in ast_children(n) {
                if !out.contains_key(&(c as *const ExprNode)) {
                    stack.push((c, false));
                }
            }
            continue;
        }
        let d = |c: &ExprNode| -> usize { out[&(c as *const ExprNode)] };
        let (key, kind, pure) = match n {
            ExprNode::Num(v) => (DagKey::Num(v.to_bits()), DagKind::Num(*v), true),
            ExprNode::Str(s) => (
                DagKey::Str(s.clone()),
                DagKind::Str(Arc::from(s.as_str())),
                true,
            ),
            ExprNode::Ident(name) => (
                DagKey::Ident(name.clone()),
                DagKind::Ident(name.clone()),
                true,
            ),
            ExprNode::Unary { op, arg } => {
                let a = d(arg);
                (
                    DagKey::Unary(*op, a),
                    DagKind::Unary { op: *op, arg: a },
                    nodes[a].pure,
                )
            }
            ExprNode::Binary { op, left, right } => {
                let (l, r) = (d(left), d(right));
                (
                    DagKey::Binary(*op, l, r),
                    DagKind::Binary {
                        op: *op,
                        left: l,
                        right: r,
                    },
                    nodes[l].pure && nodes[r].pure,
                )
            }
            ExprNode::Cond { cond, then, else_ } => {
                let (c, t, e) = (d(cond), d(then), d(else_));
                (
                    DagKey::Cond(c, t, e),
                    DagKind::Cond {
                        cond: c,
                        then: t,
                        else_: e,
                    },
                    nodes[c].pure && nodes[t].pure && nodes[e].pure,
                )
            }
            ExprNode::Call { callee, args } => {
                let c = d(callee);
                let a: Vec<usize> = args.iter().map(d).collect();
                let builtin_callee =
                    matches!(&nodes[c].kind, DagKind::Ident(name) if is_builtin_name(name));
                let pure = builtin_callee && a.iter().all(|i| nodes[*i].pure);
                (
                    DagKey::Call(c, a.clone()),
                    DagKind::Call {
                        callee: c,
                        args: a,
                        builtin_callee,
                    },
                    pure,
                )
            }
            ExprNode::Prop { object, name } => {
                let o = d(object);
                (
                    DagKey::Prop(o, name.clone()),
                    DagKind::Prop {
                        object: o,
                        name: name.clone(),
                    },
                    nodes[o].pure,
                )
            }
        };
        let id = match interned.get(&key) {
            Some(id) => *id,
            None => {
                let id = nodes.len();
                nodes.push(DagNode { pure, kind });
                interned.insert(key, id);
                id
            }
        };
        out.insert(addr, id);
    }
    let root = out[&(ast as *const ExprNode)];
    Dag { nodes, root }
}

/// Per-evaluation memo for pure nodes.
struct DagMemo {
    values: Vec<Option<Value>>,
    stamps: Vec<u64>,
    epoch: u64,
}

impl Dag {
    fn eval(
        &self,
        id: usize,
        scope: &dyn ExprObject,
        m: &mut DagMemo,
    ) -> Result<Value, ExpressionError> {
        let node = &self.nodes[id];
        if node.pure
            && m.stamps[id] == m.epoch
            && let Some(v) = &m.values[id]
        {
            return Ok(v.clone());
        }
        let v = match &node.kind {
            DagKind::Num(v) => return Ok(Value::Number(*v)),
            DagKind::Str(s) => return Ok(Value::String(s.clone())),
            DagKind::Ident(name) => lookup_ident(name, scope)?,
            DagKind::Unary { op, arg } => {
                let a = self.eval(*arg, scope, m)?;
                eval_unary(*op, &a)?
            }
            DagKind::Binary { op, left, right } => {
                if *op == BinaryOp::And {
                    let l = self.eval(*left, scope, m)?;
                    Value::Bool(if l.truthy() {
                        self.eval(*right, scope, m)?.truthy()
                    } else {
                        false
                    })
                } else if *op == BinaryOp::Or {
                    let l = self.eval(*left, scope, m)?;
                    Value::Bool(if l.truthy() {
                        true
                    } else {
                        self.eval(*right, scope, m)?.truthy()
                    })
                } else {
                    let l = self.eval(*left, scope, m)?;
                    let r = self.eval(*right, scope, m)?;
                    eval_binary(*op, &l, &r)?
                }
            }
            DagKind::Cond { cond, then, else_ } => {
                if self.eval(*cond, scope, m)?.truthy() {
                    self.eval(*then, scope, m)?
                } else {
                    self.eval(*else_, scope, m)?
                }
            }
            DagKind::Prop { object, name } => {
                let obj = self.eval(*object, scope, m)?;
                read_property(&obj, name)?
            }
            DagKind::Call {
                callee,
                args,
                builtin_callee,
            } => {
                let c = self.eval(*callee, scope, m)?;
                if !callee_is_callable(&c) {
                    return Err(ExpressionError::evaluate(format!(
                        "Attempted to call {}",
                        c.describe()
                    )));
                }
                let argv = args
                    .iter()
                    .map(|a| self.eval(*a, scope, m))
                    .collect::<Result<Vec<_>, _>>()?;
                let v = call_value(&c, &argv)?;
                // A scope-provided (non-builtin) function may have side effects:
                // nothing memoized before it returned is reused after.
                if !builtin_callee {
                    m.epoch += 1;
                }
                v
            }
        };
        if node.pure {
            m.values[id] = Some(v.clone());
            m.stamps[id] = m.epoch;
        }
        Ok(v)
    }

    /// Evaluate with a fresh memo (epochs start at 1; stamp 0 = never stamped).
    fn evaluate(&self, scope: &dyn ExprObject) -> Result<Value, ExpressionError> {
        let n = self.nodes.len();
        let mut memo = DagMemo {
            values: vec![None; n],
            stamps: vec![0; n],
            epoch: 1,
        };
        self.eval(self.root, scope, &mut memo)
    }
}

/* ------------------------------------------------------------------ */
/* Public API                                                          */
/* ------------------------------------------------------------------ */

/// A parsed expression, evaluated through the shared-subexpression DAG.
/// `Send + Sync`; evaluation takes `&self` and may be reentrant.
#[derive(Debug)]
pub struct CompiledExpression {
    pub source: String,
    pub ast: ExprNode,
    // Built on first evaluation (compile-only callers — validation, UI
    // introspection — never pay for it).
    dag: OnceLock<Dag>,
}

impl CompiledExpression {
    fn eval_root(&self, scope: &dyn ExprObject) -> Result<Value, ExpressionError> {
        self.dag
            .get_or_init(|| build_dag(&self.ast))
            .evaluate(scope)
    }

    /// Evaluate, returning a number | string | boolean.
    pub fn evaluate(&self, scope: &dyn ExprObject) -> Result<ExprValue, ExpressionError> {
        match self.eval_root(scope)? {
            Value::Number(n) => Ok(ExprValue::Number(n)),
            Value::String(s) => Ok(ExprValue::String(s.to_string())),
            Value::Bool(b) => Ok(ExprValue::Bool(b)),
            other => Err(ExpressionError::evaluate(format!(
                "Expression returned {}, expected a number, string, or boolean",
                other.describe()
            ))),
        }
    }

    /// Evaluate and require a number result.
    pub fn evaluate_number(&self, scope: &dyn ExprObject) -> Result<f64, ExpressionError> {
        to_number(&self.eval_root(scope)?, "Expression result")
    }

    /// Evaluate and coerce to boolean via truthiness.
    pub fn evaluate_boolean(&self, scope: &dyn ExprObject) -> Result<bool, ExpressionError> {
        Ok(self.eval_root(scope)?.truthy())
    }
}

/// Parse + compile an expression. Fails with a `Parse` error on syntax errors.
pub fn compile_expression(source: &str) -> Result<CompiledExpression, ExpressionError> {
    // JS `trim()` also strips U+FEFF.
    if source
        .trim_matches(|c: char| c.is_whitespace() || c == '\u{feff}')
        .is_empty()
    {
        return Err(ExpressionError::parse(
            "Expression must be a non-empty string",
            None,
        ));
    }
    let ast = parse_expression(source)?;
    Ok(CompiledExpression {
        source: source.to_string(),
        ast,
        dag: OnceLock::new(),
    })
}

/// One-shot convenience: compile and evaluate.
pub fn evaluate_expression(
    source: &str,
    scope: &dyn ExprObject,
) -> Result<ExprValue, ExpressionError> {
    compile_expression(source)?.evaluate(scope)
}
