//! The parser: preprocessed tokens to a syntax tree.
//!
//! After an error the parser skips to the end of the statement or item and goes
//! on, so one run reports all independent errors.

use std::collections::{HashMap, HashSet};

use crate::ast::*;
use crate::diagnostic::Diagnostic;
use crate::lexer::{Punct, Token, TokenKind, is_valid_number};
use crate::pp::{char_value, parse_int};
use crate::span::Span;

mod decl;
mod effect;

/// The deepest nesting that the parser accepts, counted over the statements, the
/// brackets and the operators around a token. A recursive walk over the tree, `Drop`
/// included, then stays within a small stack.
pub const MAX_DEPTH: usize = 128;

/// The longest row of binary operators or `else if` tests that nests. Longer ones are
/// lists.
const MAX_ROW: usize = 16;

/// Parsing stops after this many errors.
const MAX_ERRORS: usize = 100;

const SCALARS: [&str; 21] = [
    "bool",
    "int",
    "uint",
    "dword",
    "half",
    "float",
    "double",
    "min16float",
    "min10float",
    "min16int",
    "min12int",
    "min16uint",
    "int16_t",
    "uint16_t",
    "int32_t",
    "uint32_t",
    "int64_t",
    "uint64_t",
    "float16_t",
    "float32_t",
    "float64_t",
];

/// Types that take arguments in `<>`.
const TEMPLATE_TYPES: [&str; 40] = [
    "vector",
    "matrix",
    "Texture1D",
    "Texture1DArray",
    "Texture2D",
    "Texture2DArray",
    "Texture2DMS",
    "Texture2DMSArray",
    "Texture3D",
    "TextureCube",
    "TextureCubeArray",
    "Buffer",
    "RWBuffer",
    "StructuredBuffer",
    "RWStructuredBuffer",
    "AppendStructuredBuffer",
    "ConsumeStructuredBuffer",
    "RWTexture1D",
    "RWTexture1DArray",
    "RWTexture2D",
    "RWTexture2DArray",
    "RWTexture3D",
    "RasterizerOrderedBuffer",
    "RasterizerOrderedStructuredBuffer",
    "RasterizerOrderedTexture1D",
    "RasterizerOrderedTexture1DArray",
    "RasterizerOrderedTexture2D",
    "RasterizerOrderedTexture2DArray",
    "RasterizerOrderedTexture3D",
    "RWTexture2DMS",
    "RWTexture2DMSArray",
    "FeedbackTexture2D",
    "FeedbackTexture2DArray",
    "ConstantBuffer",
    "TextureBuffer",
    "PointStream",
    "LineStream",
    "TriangleStream",
    "InputPatch",
    "OutputPatch",
];

const OTHER_TYPES: [&str; 15] = [
    "void",
    "string",
    "sampler",
    "sampler1D",
    "sampler2D",
    "sampler3D",
    "samplerCUBE",
    "SamplerState",
    "SamplerComparisonState",
    "texture",
    "texture1D",
    "texture2D",
    "texture3D",
    "textureCUBE",
    "ByteAddressBuffer",
];

/// `word` is reserved, so it cannot be a name. FXC and DXC both reject these. Words
/// such as `precise`, `sample` and `pass`, and the names of types, can be names.
#[rustfmt::skip]
fn is_reserved(word: &str) -> bool {
    matches!(
        word,
        "if" | "else" | "for" | "while" | "do" | "switch" | "case" | "default" | "break"
            | "continue" | "discard" | "return" | "struct" | "enum" | "namespace" | "typedef"
            | "cbuffer" | "tbuffer" | "true" | "false" | "technique" | "technique10"
            | "technique11" | "Technique" | "sampler_state" | "asm" | "static" | "uniform"
            | "extern" | "const" | "shared" | "volatile" | "groupshared" | "inline"
            | "row_major" | "column_major" | "nointerpolation" | "linear" | "centroid"
            | "noperspective" | "in" | "out" | "inout" | "snorm" | "unorm" | "point" | "line"
            | "triangle" | "lineadj" | "triangleadj" | "export" | "register" | "packoffset"
            | "class" | "interface" | "template" | "typename" | "using" | "operator" | "auto"
            | "catch" | "const_cast" | "delete" | "dynamic_cast" | "explicit" | "friend"
            | "goto" | "mutable" | "new" | "private" | "protected" | "public"
            | "reinterpret_cast" | "signed" | "sizeof" | "static_cast" | "throw" | "try"
            | "union" | "unsigned" | "virtual" | "void"
    )
}

/// The token can be a name.
fn is_name(t: &Token) -> bool {
    t.kind == TokenKind::Ident && !is_reserved(&t.text)
}

/// The type of `unsigned int2` or `signed int2`.
fn int_with_sign(sign: &str, word: &str) -> Option<String> {
    let sized = word.starts_with("int") && !word.ends_with("_t") && is_builtin_type(word);
    let prefix = if sign == "unsigned" { "u" } else { "" };
    sized.then(|| format!("{prefix}{word}"))
}

fn is_template_type(word: &str) -> bool {
    TEMPLATE_TYPES.contains(&word)
}

/// `word` names a type that HLSL defines, for example `float3x4` or `sampler2D`.
pub fn is_builtin_type(word: &str) -> bool {
    if is_template_type(word) || OTHER_TYPES.contains(&word) || word == "RWByteAddressBuffer" {
        return true;
    }
    let dim = |c: u8| (b'1'..=b'4').contains(&c);
    SCALARS.iter().any(|scalar| {
        word.strip_prefix(scalar)
            .is_some_and(|rest| match rest.as_bytes() {
                [] => true,
                [n] => dim(*n),
                [n, b'x', m] => dim(*n) && dim(*m),
                _ => false,
            })
    })
}

/// The last part of a qualified name.
fn unqualified(name: &str) -> &str {
    name.rsplit("::").next().unwrap_or(name)
}

/// `outer::inner`, with the span of both.
fn join(mut outer: Ident, inner: Ident) -> Ident {
    outer.name.push_str("::");
    outer.name.push_str(&inner.name);
    outer.span = outer.span.to(inner.span);
    outer
}

/// Declared names, each with the ids of the namespaces and structs right around its
/// declarations.
type Names = HashMap<String, HashSet<usize>>;

/// The place of an `if`, its condition and its statement.
type Arm = (Span, Expr, Stmt);

/// `first op a op b ...`, where each operator takes all before it as its left operand.
struct Row {
    first: Expr,
    /// Each operator with its right operand and the depth of that.
    rest: Vec<(BinaryOp, Expr, usize)>,
    /// The depth of `first`.
    depth: usize,
}

impl Row {
    fn new(first: Expr, depth: usize) -> Row {
        Row {
            first,
            rest: Vec::new(),
            depth,
        }
    }

    fn push(&mut self, op: BinaryOp, right: Expr, depth: usize) {
        self.rest.push((op, right, depth));
    }
}

/// An error was reported; the caller recovers.
struct Stop;

type PResult<T> = Result<T, Stop>;

/// Parses preprocessed tokens into a syntax tree. `fxc` selects the rules of FXC where
/// it and DXC differ. `eof` is where an error at the end
/// of the input points: the end of the main file.
pub fn parse_tokens(
    mut tokens: Vec<Token>,
    fxc: bool,
    eof: Span,
    diagnostics: &mut Vec<Diagnostic>,
) -> TranslationUnit {
    // The depth of the braces of an `asm` block, which has a syntax of its own.
    let mut asm: Option<usize> = None;
    let mut strays = 0;
    tokens.retain(|t| {
        asm = match asm {
            _ if t.is_word("asm") => Some(0),
            Some(depth) if t.is(Punct::LBrace) => Some(depth + 1),
            Some(depth) if t.is(Punct::RBrace) && depth > 1 => Some(depth - 1),
            Some(0) => None,
            Some(_) if t.is(Punct::RBrace) => None,
            asm => asm,
        };
        if t.kind == TokenKind::Other && asm.is_none() && strays < MAX_ERRORS {
            strays += 1;
            let message = if t.text.starts_with('"') {
                "this string has no closing quote".to_string()
            } else {
                format!("unexpected character `{}`", t.text)
            };
            diagnostics.push(Diagnostic::error(t.site(), message));
        }
        t.kind != TokenKind::Other
    });
    let mut parser = Parser {
        tokens,
        pos: 0,
        fxc,
        types: Names::new(),
        templates: Names::new(),
        matrix_types: Names::new(),
        outer_ids: HashMap::new(),
        path: Vec::new(),
        vars: Vec::new(),
        var_count: HashMap::new(),
        unnamed: 0,
        in_struct: false,
        angles: 0,
        diagnostics,
        errors: 0,
        depth: 0,
        tree_depth: 0,
        eof,
    };
    let mut items = Vec::new();
    while parser.pos < parser.tokens.len() {
        let start = parser.pos;
        if parser.item(&mut items).is_err() {
            parser.recover(false);
        }
        if parser.pos == start {
            parser.pos += 1;
        }
    }
    TranslationUnit { items }
}

struct Parser<'a> {
    tokens: Vec<Token>,
    pos: usize,
    fxc: bool,
    /// Struct, typedef and enum names declared so far.
    types: Names,
    /// The names of the function and struct templates declared so far.
    templates: Names,
    /// The typedefs of a matrix without a layout.
    matrix_types: Names,
    /// The ids of the names of namespaces and structs.
    outer_ids: HashMap<String, usize>,
    /// The namespaces and structs the parser is in, outermost first.
    path: Vec<usize>,
    /// The variables in scope, innermost last.
    vars: Vec<String>,
    /// How many variables in scope have each name.
    var_count: HashMap<String, usize>,
    /// How many structs without a name there were.
    unnamed: usize,
    /// The parser is in the body of a struct.
    in_struct: bool,
    /// How many `<...>` lists are open since the last bracket: `>` closes them.
    angles: usize,
    diagnostics: &'a mut Vec<Diagnostic>,
    errors: usize,
    /// How many levels deep the parser is.
    depth: usize,
    /// The depth of the expression tree that was built last.
    tree_depth: usize,
    eof: Span,
}

impl Parser<'_> {
    // Token access.

    fn peek(&self) -> Option<&Token> {
        self.tokens.get(self.pos)
    }

    fn peek_at(&self, n: usize) -> Option<&Token> {
        self.tokens.get(self.pos + n)
    }

    fn at(&self, punct: Punct) -> bool {
        self.peek().is_some_and(|t| t.is(punct))
    }

    fn is_at(&self, p: usize, punct: Punct) -> bool {
        self.tokens.get(p).is_some_and(|t| t.is(punct))
    }

    fn at_word(&self, word: &str) -> bool {
        self.peek().is_some_and(|t| t.is_word(word))
    }

    fn eat(&mut self, punct: Punct) -> bool {
        let found = self.at(punct);
        self.pos += usize::from(found);
        found
    }

    fn eat_word(&mut self, word: &str) -> bool {
        let found = self.at_word(word);
        self.pos += usize::from(found);
        found
    }

    /// Takes one `>` and returns its span. A `>>` is split, so that
    /// `vector<vector<float, 2>>` closes twice.
    fn eat_gt(&mut self) -> Option<Span> {
        if self.at(Punct::Gt) {
            let site = self.here();
            self.pos += 1;
            return Some(site);
        }
        let t = self.tokens.get_mut(self.pos).filter(|t| t.is(Punct::Shr))?;
        let mut first = t.site();
        if t.expanded_from.is_none() {
            first.end = first.start + 1;
        }
        t.kind = TokenKind::Punct(Punct::Gt);
        t.text = ">".to_string();
        t.span.start += 1;
        Some(first)
    }

    fn here(&self) -> Span {
        self.peek().map_or(self.eof, Token::site)
    }

    fn prev(&self) -> Span {
        self.pos
            .checked_sub(1)
            .and_then(|i| self.tokens.get(i))
            .map_or(self.eof, Token::site)
    }

    fn since(&self, start: Span) -> Span {
        start.to(self.prev())
    }

    /// Reports an error. After too many, the parser jumps to the end of the input.
    fn error(&mut self, span: Span, message: impl Into<String>) -> Stop {
        if self.errors < MAX_ERRORS {
            self.diagnostics.push(Diagnostic::error(span, message));
            self.errors += 1;
            if self.errors == MAX_ERRORS {
                self.give_up(span, "there are too many errors");
            }
        }
        Stop
    }

    /// Reports the last error, and jumps to the end of the input.
    fn give_up(&mut self, span: Span, message: impl Into<String>) -> Stop {
        self.diagnostics.push(Diagnostic::error(span, message));
        self.errors = MAX_ERRORS;
        self.pos = self.tokens.len();
        Stop
    }

    fn too_deep(&mut self, span: Span) -> Stop {
        if self.errors == MAX_ERRORS {
            return Stop;
        }
        let message = format!("the code is nested more than {MAX_DEPTH} levels deep");
        self.give_up(span, message)
    }

    fn expected(&mut self, what: &str) -> Stop {
        let message = match self.peek() {
            Some(t) => format!("expected {what}, found `{}`", t.text),
            None => format!("expected {what}, found the end of the input"),
        };
        let here = self.here();
        self.error(here, message)
    }

    fn expect(&mut self, punct: Punct) -> PResult<()> {
        if self.eat(punct) {
            Ok(())
        } else {
            Err(self.expected(&format!("`{}`", punct.as_str())))
        }
    }

    /// Runs `f` one level deeper, or reports an error past `MAX_DEPTH`.
    fn nested<T>(&mut self, f: impl FnOnce(&mut Self) -> PResult<T>) -> PResult<T> {
        if self.depth >= MAX_DEPTH {
            let here = self.here();
            return Err(self.too_deep(here));
        }
        self.depth += 1;
        let result = f(self);
        self.depth -= 1;
        result
    }

    /// Skips to the end of the statement or item: past a `;` or a `{}` block. In a
    /// block, a `}` that closes the block stays for the block.
    fn recover(&mut self, in_block: bool) {
        self.skip(in_block, false);
    }

    /// Like `recover` in a block, but also stops before a `case` or `default` label.
    fn recover_in_switch(&mut self) {
        self.skip(true, true);
    }

    fn skip(&mut self, in_block: bool, stop_at_labels: bool) {
        let mut depth = 0usize;
        while let Some(t) = self.peek() {
            if stop_at_labels && depth == 0 && (t.is_word("case") || t.is_word("default")) {
                return;
            }
            if t.is(Punct::LBrace) {
                depth += 1;
            } else if t.is(Punct::RBrace) {
                if depth == 0 {
                    if !in_block {
                        self.pos += 1;
                    }
                    return;
                }
                depth -= 1;
                if depth == 0 {
                    self.pos += 1;
                    return;
                }
            } else if t.is(Punct::Semi) && depth == 0 {
                self.pos += 1;
                return;
            }
            self.pos += 1;
        }
    }

    // Names and types.

    fn at_name(&self) -> bool {
        self.peek().is_some_and(is_name)
    }

    fn ident(&mut self) -> PResult<Ident> {
        if self.at_name() {
            self.word()
        } else {
            Err(self.expected("a name"))
        }
    }

    /// Any word, also a keyword: for members, swizzles and sampler states.
    fn word(&mut self) -> PResult<Ident> {
        match self.peek() {
            Some(t) if t.kind == TokenKind::Ident => {
                let ident = Ident {
                    name: t.text.clone(),
                    span: t.site(),
                };
                self.pos += 1;
                Ok(ident)
            }
            _ => Err(self.expected("a name")),
        }
    }

    fn is_type_name(&self, name: &str) -> bool {
        is_builtin_type(name) || self.is_declared(&self.types, name)
    }

    /// `name` was declared. A qualified name is known by its last two parts.
    fn is_declared(&self, names: &Names, name: &str) -> bool {
        let name = name.trim_start_matches("::");
        let Some((outer, last)) = name.rsplit_once("::") else {
            return names.contains_key(name);
        };
        let id = self.outer_ids.get(unqualified(outer));
        id.is_some_and(|id| names.get(last).is_some_and(|outers| outers.contains(id)))
    }

    /// The id of the name of a namespace or struct.
    fn outer_id(&mut self, name: &str) -> usize {
        let next = self.outer_ids.len();
        *self.outer_ids.entry(name.to_string()).or_insert(next)
    }

    /// Declares a name in the current namespace or struct.
    fn declare_in(&mut self, names: fn(&mut Self) -> &mut Names, name: &str) {
        let (outer, last) = match name.rsplit_once("::") {
            Some((outer, last)) => (Some(self.outer_id(unqualified(outer))), last),
            None => (self.path.last().copied(), name),
        };
        let outers = names(self).entry(last.to_string()).or_default();
        outers.extend(outer);
    }

    fn declare_type(&mut self, name: &str) {
        self.declare_in(|p| &mut p.types, name);
    }

    fn declare_template(&mut self, name: &str) {
        self.declare_in(|p| &mut p.templates, name);
    }

    /// `name` is a type or a function that takes arguments in `<>`.
    fn is_template(&self, name: &str) -> bool {
        is_template_type(name) || self.is_declared(&self.templates, name)
    }

    /// The name at `p` with its `::` parts, for example `N::M::x` or `::x`, and the
    /// index after it.
    fn qualified_at(&self, mut p: usize) -> Option<(String, usize)> {
        let mut name = String::new();
        if self.is_at(p, Punct::ColonColon) {
            name.push_str("::");
            p += 1;
        }
        name.push_str(&self.tokens.get(p).filter(|t| is_name(t))?.text);
        p += 1;
        while self.is_at(p, Punct::ColonColon)
            && let Some(next) = self.tokens.get(p + 1).filter(|t| is_name(t))
        {
            name.push_str("::");
            name.push_str(&next.text);
            p += 2;
        }
        Some((name, p))
    }

    /// If the tokens at `p` name a type, the index after it, with its arguments in `<>`.
    fn type_at(&self, p: usize) -> Option<usize> {
        let t = self.tokens.get(p)?;
        if t.is_word("unsigned") || t.is_word("signed") {
            let next = self.tokens.get(p + 1)?;
            let sized =
                next.kind == TokenKind::Ident && int_with_sign(&t.text, &next.text).is_some();
            return Some(p + 1 + usize::from(sized));
        }
        if t.is_word("void") {
            return Some(p + 1);
        }
        let (name, end) = self.qualified_at(p)?;
        if !self.is_type_name(&name) {
            return None;
        }
        if self.is_template(&name) && self.is_at(end, Punct::Lt) {
            return self.after_template_args(end);
        }
        Some(end)
    }

    /// The name of a type. `unsigned int2` is `uint2`, and `signed` is `int`.
    fn type_name(&mut self) -> PResult<Ident> {
        let start = self.here();
        if let Some(sign) = ["unsigned", "signed"].into_iter().find(|w| self.at_word(w)) {
            self.pos += 1;
            let sized = self
                .peek()
                .filter(|t| t.kind == TokenKind::Ident)
                .and_then(|t| int_with_sign(sign, &t.text));
            self.pos += usize::from(sized.is_some());
            let plain = if sign == "unsigned" { "uint" } else { "int" };
            return Ok(Ident {
                name: sized.unwrap_or_else(|| plain.to_string()),
                span: self.since(start),
            });
        }
        if self.at_word("void") {
            return self.word();
        }
        let global = self.eat(Punct::ColonColon);
        if !self.at_name() {
            return Err(self.expected("a type"));
        }
        let mut name = self.word()?;
        if global {
            name.name.insert_str(0, "::");
            name.span = start.to(name.span);
        }
        while self.eat(Punct::ColonColon) {
            name = join(name, self.ident()?);
        }
        Ok(name)
    }

    fn declare(&mut self, name: &str) {
        self.vars.push(name.to_string());
        *self.var_count.entry(name.to_string()).or_default() += 1;
    }

    /// Ends the scopes opened since `vars` had `mark` names.
    fn end_scope(&mut self, mark: usize) {
        while self.vars.len() > mark {
            let name = self.vars.pop().expect("longer than mark");
            if let Some(count) = self.var_count.get_mut(&name) {
                *count -= 1;
                if *count == 0 {
                    self.var_count.remove(&name);
                }
            }
        }
    }

    /// Parses a type. Leaves the depth of its deepest expression argument in `tree_depth`.
    fn type_ref(&mut self) -> PResult<TypeRef> {
        let start = self.here();
        let kind = ["struct", "class", "enum", "typename"]
            .into_iter()
            .find(|w| self.at_word(w));
        self.pos += usize::from(kind.is_some());
        let name = self.type_name()?;
        if kind.is_some_and(|k| k != "typename") && !self.is_type_name(&name.name) {
            // `struct S;` declares a struct that is defined later.
            self.declare_type(&name.name);
        }
        let mut args = Vec::new();
        let mut span = self.since(start);
        self.tree_depth = 0;
        if self.at(Punct::Lt) && (self.is_template(&name.name) || !self.is_type_name(&name.name)) {
            let close;
            (args, close) = self.template_args()?;
            span = span.to(close);
        }
        Ok(TypeRef { span, name, args })
    }

    /// The arguments in `<...>` and the place of the `>`. Leaves the depth of the
    /// deepest argument in `tree_depth`.
    fn template_args(&mut self) -> PResult<(Vec<TypeArg>, Span)> {
        self.expect(Punct::Lt)?;
        let mut args = Vec::new();
        let mut deepest = 0;
        if let Some(close) = self.eat_gt() {
            return Ok((args, close));
        }
        let close = self.nested(|p| {
            loop {
                args.push(p.in_angles(Self::type_arg)?);
                deepest = deepest.max(p.tree_depth);
                if let Some(close) = p.eat_gt() {
                    return Ok(close);
                }
                p.expect(Punct::Comma)?;
            }
        })?;
        self.tree_depth = deepest;
        Ok((args, close))
    }

    /// Runs `f` for an argument in a `<...>` list, where `>` closes the list.
    fn in_angles<T>(&mut self, f: impl FnOnce(&mut Self) -> T) -> T {
        let outer = self.angles;
        self.angles += 1;
        let result = f(self);
        self.angles = outer;
        result
    }

    /// One template argument: a type, a type after a modifier, or a constant.
    fn type_arg(&mut self) -> PResult<TypeArg> {
        let start = self.pos;
        let mut modifiers = self.modifiers();
        let keyword = ["struct", "class", "enum", "typename"]
            .iter()
            .any(|w| self.at_word(w));
        let ends_type = |end| {
            [Punct::Comma, Punct::Gt, Punct::Shr, Punct::LBracket]
                .into_iter()
                .any(|punct| self.is_at(end, punct))
        };
        let is_type = keyword || self.type_at(self.pos).is_some_and(ends_type);
        if !is_type {
            self.pos = start;
            return Ok(TypeArg::Expr(self.ternary()?));
        }
        let ty = self.type_ref()?;
        if self.at(Punct::LBracket) {
            let mut deepest = self.tree_depth;
            let mut sizes = Vec::new();
            while self.eat(Punct::LBracket) {
                sizes.push(self.ternary()?);
                deepest = deepest.max(self.tree_depth);
                self.expect(Punct::RBracket)?;
            }
            self.tree_depth = deepest;
            return Ok(TypeArg::Array(ty, sizes));
        }
        // `const` changes nothing for a value that is only read.
        modifiers.retain(|m| *m != Modifier::Const);
        Ok(if modifiers.is_empty() {
            TypeArg::Type(ty)
        } else {
            TypeArg::Modified(modifiers, ty)
        })
    }

    /// The modifiers before a type.
    fn modifiers(&mut self) -> Vec<Modifier> {
        let mut modifiers = Vec::new();
        while let Some(m) = self.modifier_at(self.pos) {
            modifiers.push(m);
            self.pos += 1;
        }
        modifiers
    }

    /// The modifier at `p`. The ones that can also be names, such as `precise`, need
    /// a word after them.
    fn modifier_at(&self, p: usize) -> Option<Modifier> {
        let t = self.tokens.get(p).filter(|t| t.kind == TokenKind::Ident)?;
        let before_word = || {
            self.tokens
                .get(p + 1)
                .is_some_and(|n| n.kind == TokenKind::Ident)
        };
        Modifier::from_word(&t.text).filter(|_| is_reserved(&t.text) || before_word())
    }

    /// Takes the modifiers between a type and a name, as in `float const x`.
    fn modifiers_after_type(&mut self, modifiers: &mut Vec<Modifier>) {
        while let (Some(t), Some(next)) = (self.peek(), self.peek_at(1))
            && next.kind == TokenKind::Ident
            && is_reserved(&t.text)
            && let Some(m) = Modifier::from_word(&t.text)
        {
            modifiers.push(m);
            self.pos += 1;
        }
    }

    /// The tokens from here start a declaration: modifiers, then a type and a name.
    fn at_declaration(&self) -> bool {
        let mut p = self.pos;
        while let Some(t) = self.tokens.get(p)
            && self.modifier_at(p).is_some()
        {
            if is_reserved(&t.text) {
                return true;
            }
            p += 1;
        }
        let word = |w: &str| self.tokens.get(p).is_some_and(|t| t.is_word(w));
        if [
            "struct",
            "class",
            "enum",
            "typedef",
            "using",
            "unsigned",
            "signed",
            "_Static_assert",
        ]
        .into_iter()
        .any(word)
        {
            return true;
        }
        let end = self.type_at(p).or_else(|| {
            let (_, end) = self.qualified_at(p)?;
            Some(end)
        });
        end.and_then(|end| self.tokens.get(end))
            .is_some_and(|n| is_name(n) || n.is_word("const") || n.is_word("static"))
    }

    /// The index after the `>` that closes the `<` at `p`, if the list closes
    /// before a `;` or a brace.
    fn after_template_args(&self, mut p: usize) -> Option<usize> {
        let mut angles = 0usize;
        let mut brackets = 0usize;
        // No real list is longer, and a line of open lists stays linear.
        for t in self.tokens[p..].iter().take(1000) {
            p += 1;
            match t.kind {
                TokenKind::Punct(Punct::LParen | Punct::LBracket) => brackets += 1,
                TokenKind::Punct(Punct::RParen | Punct::RBracket) => {
                    brackets = brackets.checked_sub(1)?;
                }
                TokenKind::Punct(Punct::Semi | Punct::LBrace | Punct::RBrace) => return None,
                TokenKind::Punct(Punct::Lt) if brackets == 0 => angles += 1,
                TokenKind::Punct(Punct::Gt) if brackets == 0 => angles -= 1,
                // With one open list, `>>` is a shift.
                TokenKind::Punct(Punct::Shr) if brackets == 0 && angles > 1 => angles -= 2,
                // The first half closes this list, and the second one the list around it.
                TokenKind::Punct(Punct::Shr) if brackets == 0 && self.angles > 0 => {
                    return Some(p - 1);
                }
                _ => {}
            }
            if angles == 0 {
                return Some(p);
            }
        }
        None
    }

    /// Runs `item` for each entry of a `{}` body after the `{`, through the `}`.
    /// After an error it goes on at the next entry.
    fn body_list<T>(&mut self, mut item: impl FnMut(&mut Self) -> PResult<T>) -> PResult<Vec<T>> {
        let mut list = Vec::new();
        while !self.eat(Punct::RBrace) {
            if self.peek().is_none() {
                return Err(self.expected("`}`"));
            }
            let before = self.pos;
            match item(self) {
                Ok(entry) => list.push(entry),
                Err(Stop) => {
                    self.recover(true);
                    if self.pos == before && !self.at(Punct::RBrace) {
                        self.pos += 1;
                    }
                }
            }
        }
        Ok(list)
    }

    /// Attributes in `[]`, and lists of them in `[[]]`.
    fn attributes(&mut self) -> PResult<Vec<Attribute>> {
        let mut attributes = Vec::new();
        while self.at(Punct::LBracket) {
            let start = self.here();
            self.pos += 1;
            let double = self.eat(Punct::LBracket);
            let first = attributes.len();
            while !self.at(Punct::RBracket) {
                let mut name = self.word()?;
                while self.eat(Punct::ColonColon) {
                    let part = self.word()?;
                    name.name = format!("{}::{}", name.name, part.name);
                    name.span = name.span.to(part.span);
                }
                let args = if self.at(Punct::LParen) {
                    self.call_args()?
                } else {
                    Vec::new()
                };
                attributes.push(Attribute {
                    span: self.since(name.span),
                    name,
                    args,
                });
                if !(double && self.eat(Punct::Comma)) {
                    break;
                }
            }
            self.expect(Punct::RBracket)?;
            if double {
                self.expect(Punct::RBracket)?;
            }
            if let [alone] = &mut attributes[first..] {
                alone.span = self.since(start);
            }
        }
        Ok(attributes)
    }

    fn bindings(&mut self) -> PResult<Bindings> {
        let mut bindings = Bindings::default();
        while self.eat(Punct::Colon) {
            let start = self.here();
            if (self.at_word("read") || self.at_word("write"))
                && self.is_at(self.pos + 1, Punct::LParen)
            {
                bindings.access.push(Attribute {
                    name: self.word()?,
                    args: self.call_args()?,
                    span: self.since(start),
                });
                continue;
            }
            if self.eat_word("register") {
                self.expect(Punct::LParen)?;
                let mut words = Vec::new();
                // The number of words up to the one with the `[...]`, and its value.
                let mut subscript = None;
                loop {
                    words.push(self.word()?);
                    if self.eat(Punct::LBracket) {
                        subscript = Some((words.len(), self.expr()?));
                        self.expect(Punct::RBracket)?;
                    }
                    if words.len() == 3 || !self.eat(Punct::Comma) {
                        break;
                    }
                }
                self.expect(Punct::RParen)?;
                let is_space = |w: &Ident| {
                    w.name
                        .strip_prefix("space")
                        .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
                };
                let space = match words.last() {
                    Some(last) if words.len() > 1 && is_space(last) => words.pop(),
                    _ => None,
                };
                let slot_at = words.len();
                let slot = words.pop().expect("one word at least");
                let profile = words.pop();
                if !words.is_empty() {
                    return Err(self.error(self.since(start), "too many words in `register(...)`"));
                }
                let subcomponent = match subscript {
                    Some((at, index)) if at == slot_at => Some(index),
                    Some((_, index)) => {
                        return Err(self.error(index.span, "only the register can have a `[...]`"));
                    }
                    None => None,
                };
                bindings.registers.push(Register {
                    profile,
                    slot,
                    subcomponent,
                    space,
                    span: self.since(start),
                });
            } else if self.eat_word("packoffset") {
                self.expect(Punct::LParen)?;
                let slot = self.word()?;
                let component = if self.eat(Punct::Dot) {
                    Some(self.word()?)
                } else {
                    None
                };
                self.expect(Punct::RParen)?;
                let span = self.since(start);
                if bindings.packoffset.is_some() {
                    self.error(span, "a declaration can have only one `packoffset`");
                } else {
                    bindings.packoffset = Some(PackOffset {
                        slot,
                        component,
                        span,
                    });
                }
            } else {
                let semantic = self.word()?;
                // Of several semantics, FXC takes the last one and DXC the first one.
                if bindings.semantic.is_none() || self.fxc {
                    bindings.semantic = Some(semantic);
                }
            }
        }
        Ok(bindings)
    }

    fn initializer(&mut self) -> PResult<Initializer> {
        self.nested(|p| {
            let start = p.here();
            if p.at_states() {
                return p.states();
            }
            if p.eat(Punct::LBrace) {
                let mut list = Vec::new();
                while !p.eat(Punct::RBrace) {
                    list.push(p.initializer()?);
                    if !p.eat(Punct::Comma) {
                        p.expect(Punct::RBrace)?;
                        break;
                    }
                }
                return Ok(Initializer::List(list, p.since(start)));
            }
            if (p.at_word("sampler_state") || p.at_word("stateblock_state"))
                && p.is_at(p.pos + 1, Punct::LBrace)
            {
                p.pos += 1;
                return p.states();
            }
            Ok(Initializer::Expr(p.assign()?))
        })
    }

    // Statements.

    fn block(&mut self) -> PResult<Block> {
        let start = self.here();
        self.expect(Punct::LBrace)?;
        let mark = self.vars.len();
        let mut stmts = Vec::new();
        while !self.at(Punct::RBrace) {
            if self.peek().is_none() {
                return Err(self.expected("`}`"));
            }
            let before = self.pos;
            if self.stmt_into(&mut stmts).is_err() {
                self.recover(true);
            }
            if self.pos == before {
                self.pos += 1;
            }
        }
        self.pos += 1;
        self.end_scope(mark);
        Ok(Block {
            stmts,
            span: self.since(start),
        })
    }

    /// The statement after an `if`, a loop or another statement.
    fn stmt(&mut self) -> PResult<Stmt> {
        let start = self.here();
        let mut stmts = Vec::new();
        self.stmt_into(&mut stmts)?;
        let kind = match stmts.len() {
            0 => StmtKind::Empty,
            1 => return Ok(stmts.remove(0)),
            _ => StmtKind::Block(Block {
                stmts,
                span: self.since(start),
            }),
        };
        Ok(Stmt {
            attributes: Vec::new(),
            kind,
            span: self.since(start),
        })
    }

    /// Adds one statement to `stmts`, or the few that a declaration makes.
    fn stmt_into(&mut self, stmts: &mut Vec<Stmt>) -> PResult<()> {
        self.nested(|p| {
            let start = p.here();
            let attributes = p.attributes()?;
            if p.at_declaration() {
                return p.local_declaration(start, attributes, stmts);
            }
            let kind = p.stmt_kind()?;
            stmts.push(Stmt {
                attributes,
                kind,
                span: p.since(start),
            });
            Ok(())
        })
    }

    /// A declaration in a function. The type that it defines gets a statement of its
    /// own, except for a struct, which has a place for the variables after it.
    fn local_declaration(
        &mut self,
        start: Span,
        mut attributes: Vec<Attribute>,
        stmts: &mut Vec<Stmt>,
    ) -> PResult<()> {
        let mut items = Vec::new();
        if self.at_word("typedef") || self.at_word("using") || self.at_word("_Static_assert") {
            self.item(&mut items)?;
        } else {
            self.declaration(start, Vec::new(), None, &mut items)?;
        }
        let span = self.since(start);
        let mut items = items.into_iter().peekable();
        while let Some(item) = items.next() {
            let kind = match item {
                Item::Variable(v) => StmtKind::Var(v),
                Item::Enum(e) => StmtKind::Enum(e),
                Item::Typedef(t) => StmtKind::Typedef(t),
                Item::Using(u) => StmtKind::Using(u),
                Item::StaticAssert(a) => StmtKind::StaticAssert(a),
                Item::Struct(def) => StmtKind::Struct {
                    def: Box::new(def),
                    vars: match items.next_if(|i| matches!(i, Item::Variable(_))) {
                        Some(Item::Variable(v)) => Some(v),
                        _ => None,
                    },
                },
                // The declaration of a global function adds nothing here.
                Item::Function(f) if f.body.is_none() => continue,
                _ => return Err(self.error(span, "this is not allowed in a function")),
            };
            stmts.push(Stmt {
                attributes: std::mem::take(&mut attributes),
                kind,
                span,
            });
        }
        Ok(())
    }

    fn stmt_kind(&mut self) -> PResult<StmtKind> {
        if self.at(Punct::LBrace) {
            return Ok(StmtKind::Block(self.block()?));
        }
        if self.eat(Punct::Semi) {
            return Ok(StmtKind::Empty);
        }
        let word = self
            .peek()
            .filter(|t| t.kind == TokenKind::Ident)
            .map(|t| t.text.clone())
            .unwrap_or_default();
        match word.as_str() {
            "if" => self.if_stmt(),
            "for" => self.for_stmt(),
            "while" => self.while_stmt(),
            "do" => self.do_stmt(),
            "switch" => self.switch_stmt(),
            "break" | "continue" | "discard" | "return" => self.jump_stmt(),
            _ => {
                let expr = self.expr()?;
                self.expect(Punct::Semi)?;
                Ok(StmtKind::Expr(expr))
            }
        }
    }

    /// `if (a) x else if (b) y ... else z`: a loop collects the tests.
    fn if_stmt(&mut self) -> PResult<StmtKind> {
        let start = self.here();
        self.pos += 1;
        let (declaration, cond) = self.condition()?;
        let mut arms = vec![(start, cond, self.stmt()?)];
        let outer = self.depth;
        let parsed = self.else_arms(&mut arms);
        self.depth = outer;
        let otherwise = parsed?;
        let kind = if arms.len() > MAX_ROW {
            StmtKind::IfChain {
                arms: arms
                    .into_iter()
                    .map(|(_, cond, then)| (cond, then))
                    .collect(),
                otherwise,
            }
        } else {
            nested_if(arms, otherwise)
        };
        Ok(after(declaration, kind))
    }

    /// The tests after the first one. Returns the statement after the last `else`.
    fn else_arms(&mut self, arms: &mut Vec<Arm>) -> PResult<Option<Box<Stmt>>> {
        while self.eat_word("else") {
            if !self.at_plain_if() {
                return Ok(Some(Box::new(self.stmt()?)));
            }
            let start = self.here();
            self.pos += 1;
            // Up to `MAX_ROW` tests, each one is inside the `else` of the one before.
            self.depth += usize::from(arms.len() < MAX_ROW);
            let (_, cond) = self.condition()?;
            arms.push((start, cond, self.stmt()?));
        }
        Ok(None)
    }

    /// `if (` comes next, without a declaration in the condition.
    fn at_plain_if(&mut self) -> bool {
        let start = self.pos;
        let is_if = self.eat_word("if") && self.eat(Punct::LParen);
        let declares = is_if && self.at_declaration();
        self.pos = start;
        is_if && !declares
    }

    fn while_stmt(&mut self) -> PResult<StmtKind> {
        self.pos += 1;
        let (declaration, cond) = self.condition()?;
        let body = Box::new(self.stmt()?);
        Ok(match declaration {
            None => StmtKind::While { cond, body },
            Some(d) => StmtKind::For {
                init: None,
                cond: None,
                step: None,
                body: checked_body(d, cond, body),
            },
        })
    }

    /// The condition in parentheses. In `(float x = f())` the declaration comes before
    /// the statement, and the variable is the condition.
    fn condition(&mut self) -> PResult<(Option<Stmt>, Expr)> {
        self.expect(Punct::LParen)?;
        let condition = if self.at_declaration() {
            let (declaration, cond) = self.declared_condition()?;
            (Some(declaration), cond)
        } else {
            (None, self.expr()?)
        };
        self.expect(Punct::RParen)?;
        Ok(condition)
    }

    /// `float x = f()`, and `x`.
    fn declared_condition(&mut self) -> PResult<(Stmt, Expr)> {
        let start = self.here();
        let modifiers = self.modifiers();
        let ty = self.type_ref()?;
        let name = self.ident()?;
        self.expect(Punct::Eq)?;
        let init = self.initializer()?;
        self.declare(&name.name);
        let span = self.since(start);
        let value = self.node(ExprKind::Ident(name.name.clone()), name.span, 0)?;
        let declarator = Declarator {
            name,
            array: Vec::new(),
            bits: None,
            bindings: Bindings::default(),
            annotations: None,
            init: Some(init),
            span,
        };
        let declaration = Stmt {
            attributes: Vec::new(),
            kind: StmtKind::Var(VarDecl {
                attributes: Vec::new(),
                modifiers,
                ty,
                declarators: vec![declarator],
                span,
            }),
            span,
        };
        Ok((declaration, value))
    }

    fn do_stmt(&mut self) -> PResult<StmtKind> {
        self.pos += 1;
        let body = Box::new(self.stmt()?);
        if !self.eat_word("while") {
            return Err(self.expected("`while`"));
        }
        let cond = self.paren_expr()?;
        self.expect(Punct::Semi)?;
        Ok(StmtKind::DoWhile { body, cond })
    }

    fn jump_stmt(&mut self) -> PResult<StmtKind> {
        let kind = if self.eat_word("break") {
            StmtKind::Break
        } else if self.eat_word("continue") {
            StmtKind::Continue
        } else if self.eat_word("discard") {
            StmtKind::Discard
        } else {
            self.pos += 1;
            if self.at(Punct::Semi) {
                StmtKind::Return(None)
            } else {
                StmtKind::Return(Some(self.expr()?))
            }
        };
        self.expect(Punct::Semi)?;
        Ok(kind)
    }

    fn paren_expr(&mut self) -> PResult<Expr> {
        self.expect(Punct::LParen)?;
        let expr = self.expr()?;
        self.expect(Punct::RParen)?;
        Ok(expr)
    }

    fn for_stmt(&mut self) -> PResult<StmtKind> {
        self.pos += 1;
        self.expect(Punct::LParen)?;
        let start = self.here();
        let mark = self.vars.len();
        let init = if self.eat(Punct::Semi) {
            None
        } else {
            let mut stmts = Vec::new();
            if self.at_declaration() {
                self.local_declaration(start, Vec::new(), &mut stmts)?;
            } else {
                let expr = self.expr()?;
                self.expect(Punct::Semi)?;
                stmts.push(Stmt {
                    attributes: Vec::new(),
                    kind: StmtKind::Expr(expr),
                    span: self.since(start),
                });
            }
            if stmts.len() > 1 {
                return Err(self.error(start, "a `for` loop can declare only variables"));
            }
            stmts.pop().map(Box::new)
        };
        let (declaration, cond) = if self.at(Punct::Semi) {
            (None, None)
        } else if self.at_declaration() {
            let (declaration, cond) = self.declared_condition()?;
            (Some(declaration), Some(cond))
        } else {
            (None, Some(self.expr()?))
        };
        self.expect(Punct::Semi)?;
        let step = if self.at(Punct::RParen) {
            None
        } else {
            Some(self.expr()?)
        };
        self.expect(Punct::RParen)?;
        let mut body = Box::new(self.stmt()?);
        self.end_scope(mark);
        let cond = match (declaration, cond) {
            (Some(d), Some(cond)) => {
                body = checked_body(d, cond, body);
                None
            }
            (_, cond) => cond,
        };
        Ok(StmtKind::For {
            init,
            cond,
            step,
            body,
        })
    }

    fn switch_stmt(&mut self) -> PResult<StmtKind> {
        self.pos += 1;
        let (declaration, value) = self.condition()?;
        self.expect(Punct::LBrace)?;
        let mut cases: Vec<SwitchCase> = Vec::new();
        while !self.eat(Punct::RBrace) {
            if self.peek().is_none() {
                return Err(self.expected("`}`"));
            }
            let before = self.pos;
            if self.at_word("case") || self.at_word("default") {
                let start = self.here();
                let mut labels = Vec::new();
                let parsed = self.labels(&mut labels);
                // A case with a bad label stays, so that its statements have a place.
                cases.push(SwitchCase {
                    labels,
                    stmts: Vec::new(),
                    span: self.since(start),
                });
                if parsed.is_err() {
                    self.recover_in_switch();
                }
                continue;
            }
            let parsed = match cases.last_mut() {
                Some(case) => self.stmt_into(&mut case.stmts),
                None => Err(self.expected("`case` or `default`")),
            };
            match parsed {
                Ok(()) => {
                    let case = cases.last_mut().expect("checked above");
                    case.span = self.since(case.span);
                }
                Err(Stop) => {
                    self.recover_in_switch();
                    let at_label = self.at_word("case") || self.at_word("default");
                    if self.pos == before && !self.at(Punct::RBrace) && !at_label {
                        self.pos += 1;
                    }
                }
            }
        }
        let last = cases.last().filter(|c| c.stmts.is_empty());
        if let Some(span) = last.map(|c| c.span) {
            self.error(span, "the last `case` needs a statement");
        }
        Ok(after(declaration, StmtKind::Switch { value, cases }))
    }

    /// One or more `case value:` and `default:` labels.
    fn labels(&mut self, labels: &mut Vec<Option<Expr>>) -> PResult<()> {
        while self.at_word("case") || self.at_word("default") {
            if self.eat_word("case") {
                labels.push(Some(self.ternary()?));
            } else {
                self.pos += 1;
                labels.push(None);
            }
            self.expect(Punct::Colon)?;
        }
        Ok(())
    }

    // Expressions. Each function that returns an expression leaves the depth of
    // its tree in `tree_depth`, and `node` builds every node and checks the limit.

    /// Builds a node one level above its deepest child, of depth `child_depth`.
    fn node(&mut self, kind: ExprKind, span: Span, child_depth: usize) -> PResult<Expr> {
        if self.depth + child_depth >= MAX_DEPTH {
            return Err(self.too_deep(span));
        }
        self.tree_depth = child_depth + 1;
        Ok(Expr { kind, span })
    }

    fn expr(&mut self) -> PResult<Expr> {
        let first = self.assign()?;
        if !self.at(Punct::Comma) {
            return Ok(first);
        }
        let start = first.span;
        let mut deepest = self.tree_depth;
        let mut list = vec![first];
        while self.eat(Punct::Comma) {
            list.push(self.assign()?);
            deepest = deepest.max(self.tree_depth);
        }
        let span = self.since(start);
        self.node(ExprKind::Comma(list), span, deepest)
    }

    /// Assignment is right-associative. A loop collects the chain, so that
    /// `a = b = c = ...` uses no stack per link.
    fn assign(&mut self) -> PResult<Expr> {
        let value = self.ternary()?;
        if self.peek().and_then(|t| assign_op(t.kind)).is_none() {
            return Ok(value);
        }
        self.assign_to(value)
    }

    fn assign_to(&mut self, mut value: Expr) -> PResult<Expr> {
        let mut targets = Vec::new();
        while let Some(op) = self.peek().and_then(|t| assign_op(t.kind)) {
            self.pos += 1;
            targets.push((value, op, self.tree_depth));
            value = self.ternary()?;
        }
        while let Some((target, op, target_depth)) = targets.pop() {
            let span = target.span.to(value.span);
            let deepest = target_depth.max(self.tree_depth);
            let kind = ExprKind::Assign(op, Box::new(target), Box::new(value));
            value = self.node(kind, span, deepest)?;
        }
        Ok(value)
    }

    fn ternary(&mut self) -> PResult<Expr> {
        let value = self.binary()?;
        if self.at(Punct::Question) {
            self.conditional(value)
        } else {
            Ok(value)
        }
    }

    /// `cond ? a : b ? c : d`: a loop collects the conditions.
    fn conditional(&mut self, mut value: Expr) -> PResult<Expr> {
        let mut links = Vec::new();
        while self.eat(Punct::Question) {
            let cond_depth = self.tree_depth;
            let then = self.nested(Self::expr)?;
            links.push((value, then, cond_depth.max(self.tree_depth)));
            self.expect(Punct::Colon)?;
            value = self.binary()?;
        }
        if self.peek().and_then(|t| assign_op(t.kind)).is_some() {
            value = self.assign_to(value)?;
        }
        while let Some((cond, then, depth)) = links.pop() {
            let span = cond.span.to(value.span);
            let deepest = depth.max(self.tree_depth);
            let kind = ExprKind::Ternary(Box::new(cond), Box::new(then), Box::new(value));
            value = self.node(kind, span, deepest)?;
        }
        Ok(value)
    }

    fn binary(&mut self) -> PResult<Expr> {
        let first = self.unary()?;
        if self.binary_operator().is_none() {
            return Ok(first);
        }
        self.operators(first)
    }

    /// The binary operator that comes next, with its level.
    fn binary_operator(&self) -> Option<(u8, BinaryOp)> {
        let TokenKind::Punct(punct) = self.peek()?.kind else {
            return None;
        };
        let closes = match punct {
            Punct::Gt => self.angles > 0,
            // In one open list, `>>` is a shift.
            Punct::Shr => self.angles > 1,
            _ => false,
        };
        binary_op(punct).filter(|_| !closes)
    }

    /// The operators after `first`. The rows that wait for their right operand are on a
    /// stack of their own, so that the levels of the operators use no recursion.
    fn operators(&mut self, first: Expr) -> PResult<Expr> {
        let mut waiting: Vec<(Row, u8, BinaryOp)> = Vec::new();
        let mut row = Row::new(first, self.tree_depth);
        while let Some((level, op)) = self.binary_operator() {
            while let Some((mut left, _, op)) = waiting.pop_if(|(_, l, _)| *l >= level) {
                left.push(op, self.row(row)?, self.tree_depth);
                row = left;
            }
            self.pos += 1;
            waiting.push((row, level, op));
            row = Row::new(self.unary()?, self.tree_depth);
        }
        while let Some((mut left, _, op)) = waiting.pop() {
            left.push(op, self.row(row)?, self.tree_depth);
            row = left;
        }
        self.row(row)
    }

    /// The expression of a row of operators.
    fn row(&mut self, row: Row) -> PResult<Expr> {
        let Row {
            first,
            rest,
            mut depth,
        } = row;
        if rest.len() > MAX_ROW {
            let deepest = rest.iter().map(|r| r.2).fold(depth, usize::max);
            // The code for a long row keeps up to 64 operators in one expression, which is
            // cheaper than as many levels of the tree.
            let levels = rest.len().min(64) / 8;
            let last = rest.last().map_or(first.span, |r| r.1.span);
            let span = first.span.to(last);
            let rest = rest.into_iter().map(|(op, e, _)| (op, e)).collect();
            return self.node(
                ExprKind::Chain(Box::new(first), rest),
                span,
                deepest + levels,
            );
        }
        let mut left = first;
        self.tree_depth = depth;
        for (op, right, right_depth) in rest {
            depth = self.tree_depth.max(right_depth);
            let span = left.span.to(right.span);
            left = self.node(
                ExprKind::Binary(op, Box::new(left), Box::new(right)),
                span,
                depth,
            )?;
        }
        Ok(left)
    }

    // The functions on the recursive path stay small and send the bulky work to
    // helpers that return first: a debug build gives every local its own stack slot.

    fn unary(&mut self) -> PResult<Expr> {
        self.nested(Self::unary_inner)
    }

    fn unary_inner(&mut self) -> PResult<Expr> {
        if let Some(op) = self.peek().and_then(|t| prefix_op(t.kind)) {
            return self.prefix(op);
        }
        if self.at_cast() {
            return self.cast();
        }
        if self.at_word("sizeof") {
            return self.size_of();
        }
        let primary = if self.at(Punct::LParen) {
            self.paren()?
        } else {
            self.atom()?
        };
        self.postfix(primary)
    }

    fn prefix(&mut self, op: UnaryOp) -> PResult<Expr> {
        let start = self.here();
        self.pos += 1;
        let operand = self.unary()?;
        let span = start.to(operand.span);
        let depth = self.tree_depth;
        self.node(ExprKind::Unary(op, Box::new(operand)), span, depth)
    }

    fn cast(&mut self) -> PResult<Expr> {
        let start = self.here();
        let (ty, dims) = self.type_in_parens()?;
        let ty_depth = self.tree_depth;
        let operand = self.unary()?;
        let span = start.to(operand.span);
        let deepest = ty_depth.max(self.tree_depth);
        self.node(
            ExprKind::Cast(Box::new(ty), dims, Box::new(operand)),
            span,
            deepest,
        )
    }

    /// `sizeof(type)` or `sizeof value`
    fn size_of(&mut self) -> PResult<Expr> {
        let start = self.here();
        self.pos += 1;
        let kind = if self.at_cast() {
            let (ty, dims) = self.type_in_parens()?;
            ExprKind::SizeOfType(Box::new(ty), dims)
        } else {
            ExprKind::SizeOf(Box::new(self.unary()?))
        };
        let depth = self.tree_depth;
        self.node(kind, self.since(start), depth)
    }

    /// `(const float[2])`: a type with its array sizes. A value has no modifiers, so
    /// they are left out. Leaves the depth of the deepest size in `tree_depth`.
    fn type_in_parens(&mut self) -> PResult<(TypeRef, Vec<Expr>)> {
        self.expect(Punct::LParen)?;
        self.modifiers();
        let ty = self.type_ref()?;
        let mut deepest = self.tree_depth;
        self.eat_word("const");
        let mut dims = Vec::new();
        while self.eat(Punct::LBracket) {
            dims.push(self.ternary()?);
            deepest = deepest.max(self.tree_depth);
            self.expect(Punct::RBracket)?;
        }
        self.expect(Punct::RParen)?;
        self.tree_depth = deepest;
        Ok((ty, dims))
    }

    fn paren(&mut self) -> PResult<Expr> {
        let start = self.here();
        self.pos += 1;
        let angles = std::mem::take(&mut self.angles);
        let mut inner = self.expr()?;
        self.angles = angles;
        self.expect(Punct::RParen)?;
        inner.span = self.since(start);
        Ok(inner)
    }

    /// `(type)` comes next: a type name in parentheses. A variable in scope hides
    /// a type of the same name.
    fn at_cast(&self) -> bool {
        if !self.at(Punct::LParen) {
            return false;
        }
        let mut p = self.pos + 1;
        while self.modifier_at(p).is_some() {
            p += 1;
        }
        let word = |p: usize, w: &str| self.tokens.get(p).is_some_and(|t| t.is_word(w));
        let elaborated = ["struct", "class", "enum"].iter().any(|w| word(p, w));
        p += usize::from(elaborated);
        let Some(mut end) = self.type_at(p) else {
            return false;
        };
        let hidden = |t: &Token| self.var_count.contains_key(&t.text);
        if end == p + 1 && !elaborated && self.tokens.get(p).is_some_and(hidden) {
            return false;
        }
        end += usize::from(word(end, "const"));
        // The sizes in `(float[2])x`.
        while self.is_at(end, Punct::LBracket) {
            let close = |t: &Token| t.is(Punct::RBracket) || t.is(Punct::Semi);
            match self.tokens[end..].iter().take(1000).position(close) {
                Some(n) => end += n + 1,
                None => return false,
            }
        }
        self.is_at(end, Punct::RParen)
    }

    fn postfix(&mut self, mut expr: Expr) -> PResult<Expr> {
        loop {
            let depth = self.tree_depth;
            if self.eat(Punct::Dot) {
                expr = self.member_access(expr)?;
            } else if self.eat(Punct::LBracket) {
                let angles = std::mem::take(&mut self.angles);
                let index = self.expr()?;
                self.angles = angles;
                let deepest = depth.max(self.tree_depth);
                self.expect(Punct::RBracket)?;
                let span = self.since(expr.span);
                expr = self.node(
                    ExprKind::Index(Box::new(expr), Box::new(index)),
                    span,
                    deepest,
                )?;
            } else if self.at(Punct::LParen) {
                let args = self.call_args()?;
                // The name of a method and its call are one level.
                let method = matches!(expr.kind, ExprKind::Member(..));
                let deepest = (depth - usize::from(method)).max(self.tree_depth);
                let span = self.since(expr.span);
                expr = self.node(ExprKind::Call(Box::new(expr), args), span, deepest)?;
            } else if let Some(op) = self.peek().and_then(|t| postfix_op(t.kind)) {
                self.pos += 1;
                let span = self.since(expr.span);
                expr = self.node(ExprKind::Unary(op, Box::new(expr)), span, depth)?;
            } else {
                return Ok(expr);
            }
        }
    }

    /// The member after `value.`, with its template arguments before a call.
    fn member_access(&mut self, value: Expr) -> PResult<Expr> {
        let depth = self.tree_depth;
        self.eat_word("template");
        let mut name = if self.at_word("operator") {
            self.operator()?
        } else {
            self.word()?
        };
        // `x.B::f()` calls the method of the base `B`.
        while self.eat(Punct::ColonColon) {
            name = join(name, self.word()?);
        }
        let start = value.span;
        let has_args = self.at(Punct::Lt)
            && (self.is_template(unqualified(&name.name))
                || self.in_angles(|p| p.type_at(p.pos + 1)).is_some())
            && self
                .after_template_args(self.pos)
                .is_some_and(|p| self.is_at(p, Punct::LParen));
        let member = self.node(
            ExprKind::Member(Box::new(value), name),
            self.since(start),
            depth,
        )?;
        if has_args {
            self.specialize(member)
        } else {
            Ok(member)
        }
    }

    /// The template arguments after a function name, before the `(` of the call.
    fn specialize(&mut self, function: Expr) -> PResult<Expr> {
        let depth = self.tree_depth;
        let start = function.span;
        let (args, _) = self.template_args()?;
        if !self.at(Punct::LParen) {
            return Err(self.expected("`(`"));
        }
        let deepest = depth.max(self.tree_depth);
        self.node(
            ExprKind::Specialize(Box::new(function), args),
            self.since(start),
            deepest,
        )
    }

    /// Parses `(a, b, ...)`. Leaves the depth of the deepest argument in `tree_depth`.
    fn call_args(&mut self) -> PResult<Vec<Expr>> {
        self.expect(Punct::LParen)?;
        let angles = std::mem::take(&mut self.angles);
        let mut args = Vec::new();
        let mut deepest = 0;
        if !self.eat(Punct::RParen) {
            loop {
                args.push(self.assign()?);
                deepest = deepest.max(self.tree_depth);
                if self.eat(Punct::RParen) {
                    break;
                }
                self.expect(Punct::Comma)?;
            }
        }
        self.angles = angles;
        self.tree_depth = deepest;
        Ok(args)
    }

    /// A literal, a name or a constructor.
    fn atom(&mut self) -> PResult<Expr> {
        let Some(t) = self.peek().cloned() else {
            return Err(self.expected("an expression"));
        };
        let span = t.site();
        let literal = match t.kind {
            TokenKind::Int => Some(Literal::Int(decimal(&t.text))),
            TokenKind::Float => Some(Literal::Float(decimal(&t.text))),
            // The type of a character literal is `int`.
            TokenKind::Char => char_value(&t.text).map(|c| Literal::Int(c.to_string())),
            TokenKind::Str => Some(Literal::Str(t.text.clone())),
            TokenKind::Ident if t.text == "true" || t.text == "false" => {
                Some(Literal::Bool(t.text == "true"))
            }
            _ => None,
        };
        if let Some(literal) = literal {
            if matches!(t.kind, TokenKind::Int | TokenKind::Float) && !is_valid_number(&t.text) {
                self.error(span, format!("`{}` is not a valid number", t.text));
            }
            self.pos += 1;
            if let Literal::Str(mut text) = literal {
                // Adjacent strings are one string, as in C.
                while let Some(next) = self.peek().filter(|t| t.kind == TokenKind::Str) {
                    text.pop();
                    text.push_str(&next.text[1..]);
                    self.pos += 1;
                }
                let span = self.since(span);
                return self.node(ExprKind::Literal(Literal::Str(text)), span, 0);
            }
            return self.node(ExprKind::Literal(literal), span, 0);
        }
        if t.is_word("asm") && self.is_at(self.pos + 1, Punct::LBrace) {
            return self.asm_block();
        }
        let is_word = |n| self.peek_at(n).is_some_and(|t| t.kind == TokenKind::Ident);
        if (t.is_word("compile") || t.is_word("compile_fragment")) && is_word(1) && is_word(2) {
            return self.compiled_shader();
        }
        let Some((name, end)) = self.qualified_at(self.pos) else {
            return Err(self.expected("an expression"));
        };
        let has_args = self.is_at(end, Punct::Lt)
            && self.is_template(&name)
            && !self.var_count.contains_key(&name);
        if self.is_type_name(&name) && (has_args || self.is_at(end, Punct::LParen)) {
            let ty = self.type_ref()?;
            let ty_depth = self.tree_depth;
            if self.eat(Punct::ColonColon) {
                let name = self.node(ExprKind::Ident(ty.name.name), ty.name.span, ty_depth)?;
                let object = ExprKind::Specialize(Box::new(name), ty.args);
                let object = self.node(object, ty.span, ty_depth + 1)?;
                let member = ExprKind::Member(Box::new(object), self.ident()?);
                return self.node(member, self.since(span), ty_depth + 2);
            }
            if !self.at(Punct::LParen) {
                return Err(self.expected("`(`"));
            }
            let args = self.call_args()?;
            let span = self.since(span);
            let depth = ty_depth.max(self.tree_depth);
            return self.node(ExprKind::Construct(Box::new(ty), args), span, depth);
        }
        self.pos = end;
        let span = self.since(span);
        let name = self.node(ExprKind::Ident(name), span, 0)?;
        if has_args {
            self.specialize(name)
        } else {
            Ok(name)
        }
    }
}

/// Each test in the `else` of the one before.
fn nested_if(arms: Vec<Arm>, mut otherwise: Option<Box<Stmt>>) -> StmtKind {
    let mut arms = arms.into_iter().rev().peekable();
    loop {
        let (start, cond, then) = arms.next().expect("one test at least");
        let span = start.to(otherwise.as_ref().map_or(then.span, |o| o.span));
        let kind = StmtKind::If {
            cond,
            then: Box::new(then),
            otherwise,
        };
        if arms.peek().is_none() {
            return kind;
        }
        otherwise = Some(Box::new(Stmt {
            attributes: Vec::new(),
            kind,
            span,
        }));
    }
}

/// `kind`, in a block after the declaration in its condition.
fn after(declaration: Option<Stmt>, kind: StmtKind) -> StmtKind {
    let Some(declaration) = declaration else {
        return kind;
    };
    let span = declaration.span;
    let statement = Stmt {
        attributes: Vec::new(),
        kind,
        span,
    };
    StmtKind::Block(Block {
        stmts: vec![declaration, statement],
        span,
    })
}

/// The body of a loop with a declaration in its condition: each pass starts with the
/// declaration, and the loop ends when the value is false.
fn checked_body(declaration: Stmt, cond: Expr, body: Box<Stmt>) -> Box<Stmt> {
    let span = declaration.span;
    let stmt = |kind| Stmt {
        attributes: Vec::new(),
        kind,
        span,
    };
    let done = Expr {
        kind: ExprKind::Unary(UnaryOp::Not, Box::new(cond)),
        span,
    };
    let exit = stmt(StmtKind::If {
        cond: done,
        then: Box::new(stmt(StmtKind::Break)),
        otherwise: None,
    });
    Box::new(stmt(StmtKind::Block(Block {
        stmts: vec![declaration, exit, *body],
        span,
    })))
}

/// The text of a number, in decimal when it is a binary literal, a hexadecimal
/// floating-point literal or a name such as `1.#INF`.
fn decimal(text: &str) -> String {
    let lower = text.to_ascii_lowercase();
    if lower.starts_with("0b") {
        let suffix = &lower[lower.trim_end_matches(['u', 'l']).len()..];
        return match parse_int(text) {
            Some((value, _)) => format!("{value}{suffix}"),
            None => text.to_string(),
        };
    }
    if let Some((_, name)) = text.split_once('#') {
        return if name.starts_with("INF") {
            "1e999"
        } else {
            "nan"
        }
        .to_string();
    }
    let hex = lower.strip_prefix("0x").and_then(|h| h.split_once('p'));
    let Some((mantissa, exponent)) = hex else {
        return text.to_string();
    };
    let digits = exponent.trim_end_matches(['f', 'h', 'l']);
    let (whole, fraction) = mantissa.split_once('.').unwrap_or((mantissa, ""));
    let digit = |c: char| f64::from(c.to_digit(16).unwrap_or(0));
    let mut value = whole.chars().fold(0.0, |v, c| v * 16.0 + digit(c));
    let mut scale = 1.0;
    for c in fraction.chars() {
        scale /= 16.0;
        value += digit(c) * scale;
    }
    // An exponent past the range of `i32` gives infinity or 0 for its sign.
    let limit = if digits.starts_with('-') {
        i32::MIN
    } else {
        i32::MAX
    };
    let value = value * 2f64.powi(digits.parse().unwrap_or(limit));
    if value.is_finite() {
        format!("{value:e}{}", &exponent[digits.len()..])
    } else {
        "1e999".to_string()
    }
}

fn postfix_op(kind: TokenKind) -> Option<UnaryOp> {
    match kind {
        TokenKind::Punct(Punct::PlusPlus) => Some(UnaryOp::PostInc),
        TokenKind::Punct(Punct::MinusMinus) => Some(UnaryOp::PostDec),
        _ => None,
    }
}

fn prefix_op(kind: TokenKind) -> Option<UnaryOp> {
    let TokenKind::Punct(punct) = kind else {
        return None;
    };
    Some(match punct {
        Punct::Minus => UnaryOp::Neg,
        Punct::Plus => UnaryOp::Plus,
        Punct::Bang => UnaryOp::Not,
        Punct::Tilde => UnaryOp::BitNot,
        Punct::PlusPlus => UnaryOp::PreInc,
        Punct::MinusMinus => UnaryOp::PreDec,
        _ => return None,
    })
}

/// The operator of `=` (`None`) or a compound assignment such as `+=`.
fn assign_op(kind: TokenKind) -> Option<Option<BinaryOp>> {
    let TokenKind::Punct(punct) = kind else {
        return None;
    };
    Some(match punct {
        Punct::Eq => None,
        Punct::PlusEq => Some(BinaryOp::Add),
        Punct::MinusEq => Some(BinaryOp::Sub),
        Punct::StarEq => Some(BinaryOp::Mul),
        Punct::SlashEq => Some(BinaryOp::Div),
        Punct::PercentEq => Some(BinaryOp::Rem),
        Punct::ShlEq => Some(BinaryOp::Shl),
        Punct::ShrEq => Some(BinaryOp::Shr),
        Punct::AmpEq => Some(BinaryOp::BitAnd),
        Punct::PipeEq => Some(BinaryOp::BitOr),
        Punct::CaretEq => Some(BinaryOp::BitXor),
        _ => return None,
    })
}

fn binary_op(punct: Punct) -> Option<(u8, BinaryOp)> {
    Some(match punct {
        Punct::OrOr => (0, BinaryOp::Or),
        Punct::AndAnd => (1, BinaryOp::And),
        Punct::Pipe => (2, BinaryOp::BitOr),
        Punct::Caret => (3, BinaryOp::BitXor),
        Punct::Amp => (4, BinaryOp::BitAnd),
        Punct::EqEq => (5, BinaryOp::Eq),
        Punct::NotEq => (5, BinaryOp::Ne),
        Punct::Lt => (6, BinaryOp::Lt),
        Punct::Gt => (6, BinaryOp::Gt),
        Punct::LtEq => (6, BinaryOp::Le),
        Punct::GtEq => (6, BinaryOp::Ge),
        Punct::Shl => (7, BinaryOp::Shl),
        Punct::Shr => (7, BinaryOp::Shr),
        Punct::Plus => (8, BinaryOp::Add),
        Punct::Minus => (8, BinaryOp::Sub),
        Punct::Star => (9, BinaryOp::Mul),
        Punct::Slash => (9, BinaryOp::Div),
        Punct::Percent => (9, BinaryOp::Rem),
        _ => return None,
    })
}
