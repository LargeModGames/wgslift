//! The C-style preprocessor: macros, conditional blocks and includes.
//!
//! Macro expansion uses hide sets: a token that came out of macro `M` is never
//! expanded as `M` again, so recursive macros stop.

use std::collections::{HashMap, HashSet, VecDeque};
use std::rc::Rc;

use crate::diagnostic::Diagnostic;
use crate::lexer::{Punct, Token, TokenKind, lex};
use crate::span::{FileId, SourceFiles, Span};

/// The most macro expansion work one preprocessor run may do. One unit is one
/// expansion, one copied argument token, one stringified or pasted byte, or one
/// hide-set entry. This bounds the time and memory of expansion.
pub const MAX_EXPANSION_WORK: usize = 1 << 22;
/// The deepest nesting of `#include` files.
pub const MAX_INCLUDE_DEPTH: usize = 32;
/// The most files one run may include, counting a file each time it is included.
pub const MAX_INCLUDES: usize = 4096;
/// The deepest nesting of macro arguments that are expanded inside other arguments.
const MAX_EXPANSION_DEPTH: usize = 64;
/// Macros that the preprocessor defines and that cannot be changed.
const BUILT_IN: [&str; 3] = ["__LINE__", "__FILE__", "__has_include"];
const VA_ARGS: &str = "__VA_ARGS__";
const VA_ARGS_ERROR: &str = "`__VA_ARGS__` can only be in the body of a variadic macro";

/// Finds the text of a file that `#include` names.
pub trait IncludeResolver {
    /// Returns the name and text of the file. `angled` is true for `<name>` and
    /// false for `"name"`. `includer` is the name of the file with the directive.
    fn resolve(
        &mut self,
        path: &str,
        angled: bool,
        includer: &str,
    ) -> Result<(String, String), String>;
}

/// A resolver that refuses every `#include`.
#[derive(Debug, Clone, Copy, Default)]
pub struct NoIncludes;

impl IncludeResolver for NoIncludes {
    fn resolve(&mut self, path: &str, _: bool, _: &str) -> Result<(String, String), String> {
        Err(format!("cannot open `{path}`: includes are not available"))
    }
}

#[derive(Debug)]
struct Macro {
    /// The number of parameters of a function-like macro; `None` for object-like.
    params: Option<usize>,
    /// The last parameter is `...`, named `__VA_ARGS__` in the body.
    variadic: bool,
    body: Vec<Token>,
    /// For each body token, the index of the parameter it names.
    body_params: Vec<Option<usize>>,
}

impl Macro {
    /// The two definitions are identical as C requires for a redefinition.
    fn same_as(&self, other: &Macro) -> bool {
        self.params == other.params
            && self.variadic == other.variadic
            && self.body_params == other.body_params
            && self.body.len() == other.body.len()
            && self.body.iter().zip(&other.body).all(|(a, b)| {
                a.kind == b.kind && a.text == b.text && a.space_before == b.space_before
            })
    }
}

#[derive(Debug, Clone)]
struct PpToken {
    token: Token,
    /// Ids of the macros this token must not expand, sorted.
    hide: Vec<u32>,
}

impl PpToken {
    fn new(token: Token) -> PpToken {
        PpToken {
            token,
            hide: Vec::new(),
        }
    }
}

struct Cond {
    /// The branch that is open now is kept.
    active: bool,
    /// One branch of this block was kept.
    taken: bool,
    /// The block is inside a kept branch.
    parent_active: bool,
    seen_else: bool,
    span: Span,
}

/// Runs the preprocessor on `main` and returns the tokens for the parser.
pub fn preprocess(
    files: &mut SourceFiles,
    main: FileId,
    defines: &[(String, String)],
    includes: &mut dyn IncludeResolver,
    diagnostics: &mut Vec<Diagnostic>,
) -> Vec<Token> {
    preprocess_files(files, &[main], defines, includes, diagnostics)
}

/// Runs the preprocessor on `sources` in order, with one macro table, and returns
/// the tokens of all of them for the parser.
pub fn preprocess_files(
    files: &mut SourceFiles,
    sources: &[FileId],
    defines: &[(String, String)],
    includes: &mut dyn IncludeResolver,
    diagnostics: &mut Vec<Diagnostic>,
) -> Vec<Token> {
    let mut pp = Preprocessor {
        files,
        includes,
        macros: HashMap::new(),
        ids: HashMap::new(),
        out: Vec::new(),
        diagnostics,
        include_depth: 0,
        included: 0,
        once: HashSet::new(),
        expansion_depth: 0,
        work: 0,
        over_budget: false,
    };
    for (name, value) in defines {
        // A line break would end the directive and start a new line of source.
        let text = format!("#define {name} {value}").replace(['\r', '\n'], " ") + "\n";
        let file = pp.files.add(format!("<define {name}>"), text);
        pp.run_file(file);
    }
    for &source in sources {
        pp.run_file(source);
    }
    pp.out
}

struct Preprocessor<'a> {
    files: &'a mut SourceFiles,
    includes: &'a mut dyn IncludeResolver,
    macros: HashMap<String, Rc<Macro>>,
    ids: HashMap<String, u32>,
    out: Vec<Token>,
    diagnostics: &'a mut Vec<Diagnostic>,
    include_depth: usize,
    /// Files included so far, counting repeats.
    included: usize,
    /// The names of the files that had `#pragma once`.
    once: HashSet<String>,
    expansion_depth: usize,
    work: usize,
    over_budget: bool,
}

impl Preprocessor<'_> {
    fn error(&mut self, span: Span, message: impl Into<String>) {
        self.diagnostics.push(Diagnostic::error(span, message));
    }

    /// Charges `units` of expansion work. Returns false when the budget is used up;
    /// the first time, it reports an error.
    fn spend(&mut self, units: usize, site: Span) -> bool {
        if self.over_budget {
            return false;
        }
        self.work = self.work.saturating_add(units);
        if self.work > MAX_EXPANSION_WORK {
            self.over_budget = true;
            self.error(
                site,
                format!("macro expansion needs more than {MAX_EXPANSION_WORK} steps"),
            );
            return false;
        }
        true
    }

    fn run_file(&mut self, file: FileId) {
        let text = self
            .files
            .get(file)
            .map(|f| f.text.clone())
            .unwrap_or_default();
        let tokens = lex(file, &text, self.diagnostics);
        let mut conds: Vec<Cond> = Vec::new();
        let mut pending = Vec::new();
        let mut i = 0;
        while i < tokens.len() {
            let mut end = i + 1;
            while end < tokens.len() && !tokens[end].line_start {
                end += 1;
            }
            let line = &tokens[i..end];
            if line[0].is(Punct::Hash) {
                let pending = std::mem::take(&mut pending);
                self.emit(pending);
                self.directive(line, &mut conds);
            } else if conds.last().is_none_or(|c| c.active) {
                if let Some(t) = line.iter().find(|t| t.is_word(VA_ARGS)) {
                    self.error(t.span, VA_ARGS_ERROR);
                }
                pending.extend(line.iter().cloned().map(PpToken::new));
            }
            i = end;
        }
        self.emit(pending);
        for cond in conds {
            self.error(cond.span, "this `#if` has no `#endif`");
        }
    }

    fn emit(&mut self, tokens: Vec<PpToken>) {
        if tokens.is_empty() {
            return;
        }
        let expanded = self.expand(tokens);
        self.out.extend(expanded.into_iter().map(|t| t.token));
    }

    fn directive(&mut self, line: &[Token], conds: &mut Vec<Cond>) {
        let Some(name_token) = line.get(1) else {
            return;
        };
        let span = line[0].span.to(line[line.len() - 1].span);
        let name = name_token.text.as_str();
        let rest = &line[2.min(line.len())..];
        let active = conds.last().is_none_or(|c| c.active);
        match name {
            "if" | "ifdef" | "ifndef" => {
                let keep = active && self.branch_condition(name, rest, span);
                conds.push(Cond {
                    active: keep,
                    taken: keep,
                    parent_active: active,
                    seen_else: false,
                    span,
                });
            }
            "elif" | "elifdef" | "elifndef" => match conds.last_mut() {
                Some(c) if !c.seen_else => {
                    let (parent, taken) = (c.parent_active, c.taken);
                    let keep = parent && !taken && self.branch_condition(name, rest, span);
                    let c = conds.last_mut().expect("checked above");
                    c.active = keep;
                    c.taken |= keep;
                }
                Some(_) => self.error(span, format!("`#{name}` after `#else`")),
                None => self.error(span, format!("`#{name}` without `#if`")),
            },
            "else" => match conds.last_mut() {
                Some(c) if !c.seen_else => {
                    c.active = c.parent_active && !c.taken;
                    c.taken = true;
                    c.seen_else = true;
                }
                Some(_) => self.error(span, "a second `#else` in one `#if`"),
                None => self.error(span, "`#else` without `#if`"),
            },
            "endif" => {
                if conds.pop().is_none() {
                    self.error(span, "`#endif` without `#if`");
                }
            }
            _ if !active => {}
            "define" | "undef"
                if rest
                    .first()
                    .is_some_and(|t| BUILT_IN.contains(&t.text.as_str())) =>
            {
                self.error(
                    span,
                    format!("the built-in macro `{}` cannot be changed", rest[0].text),
                );
            }
            "define" => self.define(rest, span),
            "undef" => match rest.first() {
                Some(t) if t.kind == TokenKind::Ident => {
                    self.macros.remove(&t.text);
                }
                _ => self.error(span, "`#undef` needs a macro name"),
            },
            "include" => self.include(rest, span),
            "error" | "warning" => {
                // The message as written, from the first to the last token of the line.
                let text = match (rest.first(), rest.last()) {
                    (Some(a), Some(b)) => self.files.text(a.span.to(b.span)).to_string(),
                    _ => String::new(),
                };
                let message = format!("#{name} {text}").trim_end().to_string();
                if name == "error" {
                    self.error(span, message);
                } else {
                    self.diagnostics.push(Diagnostic::warning(span, message));
                }
            }
            "pragma" if rest.first().is_some_and(|t| t.is_word("once")) => {
                if let Some(file) = self.files.get(span.file) {
                    self.once.insert(file.name.clone());
                }
            }
            "line" => self.line(rest, span),
            "pragma" => {}
            _ => self.error(name_token.span, format!("unknown directive `#{name}`")),
        }
    }

    fn define(&mut self, rest: &[Token], span: Span) {
        let Some(name) = rest.first().filter(|t| t.kind == TokenKind::Ident) else {
            self.error(span, "`#define` needs a macro name");
            return;
        };
        if name.text == VA_ARGS {
            self.error(span, VA_ARGS_ERROR);
            return;
        }
        let mut body_start = 1;
        let mut params = None;
        let mut variadic = false;
        if rest
            .get(1)
            .is_some_and(|t| t.is(Punct::LParen) && !t.space_before)
        {
            let mut list = Vec::new();
            let mut i = 2;
            loop {
                match rest.get(i) {
                    Some(t) if t.is(Punct::RParen) && list.is_empty() => {
                        i += 1;
                        break;
                    }
                    Some(t) if t.is_word(VA_ARGS) => {
                        self.error(span, VA_ARGS_ERROR);
                        return;
                    }
                    Some(t)
                        if t.is(Punct::Ellipsis)
                            && rest.get(i + 1).is_some_and(|n| n.is(Punct::RParen)) =>
                    {
                        list.push(VA_ARGS.to_string());
                        variadic = true;
                        i += 2;
                        break;
                    }
                    Some(t) if t.kind == TokenKind::Ident => {
                        list.push(t.text.clone());
                        match rest.get(i + 1) {
                            Some(n) if n.is(Punct::Comma) => i += 2,
                            Some(n) if n.is(Punct::RParen) => {
                                i += 2;
                                break;
                            }
                            _ => {
                                self.error(span, "a bad parameter list in `#define`");
                                return;
                            }
                        }
                    }
                    _ => {
                        self.error(span, "a bad parameter list in `#define`");
                        return;
                    }
                }
            }
            params = Some(list);
            body_start = i;
        }
        let mut body: Vec<Token> = rest[body_start.min(rest.len())..].to_vec();
        if let Some(first) = body.first_mut() {
            first.space_before = false;
        }
        if body.first().is_some_and(|t| t.is(Punct::HashHash))
            || body.last().is_some_and(|t| t.is(Punct::HashHash))
        {
            self.error(span, "`##` cannot be at the start or end of a macro");
            return;
        }
        if !variadic && body.iter().any(|t| t.is_word(VA_ARGS)) {
            self.error(span, VA_ARGS_ERROR);
            return;
        }
        let mut index = HashMap::new();
        for (i, p) in params.iter().flatten().enumerate() {
            if index.insert(p.as_str(), i).is_some() {
                self.error(span, format!("the parameter `{p}` is named twice"));
                return;
            }
        }
        let body_params: Vec<Option<usize>> = body
            .iter()
            .map(|t| {
                (t.kind == TokenKind::Ident)
                    .then(|| index.get(t.text.as_str()).copied())
                    .flatten()
            })
            .collect();
        if params.is_some()
            && body.iter().enumerate().any(|(i, t)| {
                t.is(Punct::Hash) && body_params.get(i + 1).copied().flatten().is_none()
            })
        {
            self.error(span, "`#` must be followed by a macro parameter");
            return;
        }
        let next_id = self.ids.len() as u32;
        self.ids.entry(name.text.clone()).or_insert(next_id);
        let mac = Macro {
            params: params.map(|p| p.len()),
            variadic,
            body,
            body_params,
        };
        if let Some(old) = self.macros.insert(name.text.clone(), Rc::new(mac))
            && !old.same_as(&self.macros[&name.text])
        {
            self.diagnostics.push(Diagnostic::warning(
                span,
                format!(
                    "the macro `{}` is redefined with a different body",
                    name.text
                ),
            ));
        }
    }

    fn include(&mut self, rest: &[Token], span: Span) {
        let expanded: Vec<Token>;
        let rest = match rest.first() {
            Some(t) if t.kind == TokenKind::Str || t.is(Punct::Lt) => rest,
            _ => {
                let tokens = rest.iter().cloned().map(PpToken::new).collect();
                expanded = self.expand(tokens).into_iter().map(|t| t.token).collect();
                &expanded
            }
        };
        let (path, angled) = match rest.first() {
            Some(t) if t.kind == TokenKind::Str => {
                match t.text.strip_prefix('"').and_then(|s| s.strip_suffix('"')) {
                    Some(path) => (path.to_string(), false),
                    None => {
                        self.error(span, "the `#include` file name has no closing quote");
                        return;
                    }
                }
            }
            Some(t) if t.is(Punct::Lt) => {
                let Some(path) = self.angled_name(rest) else {
                    self.error(span, "`#include <` has no closing `>`");
                    return;
                };
                (path, true)
            }
            _ => {
                self.error(span, "`#include` needs a file name in quotes or `<>`");
                return;
            }
        };
        if self.include_depth >= MAX_INCLUDE_DEPTH {
            self.error(
                span,
                format!("includes are nested more than {MAX_INCLUDE_DEPTH} deep"),
            );
            return;
        }
        if self.included >= MAX_INCLUDES {
            if self.included == MAX_INCLUDES {
                self.included += 1;
                self.error(span, format!("more than {MAX_INCLUDES} files are included"));
            }
            return;
        }
        self.included += 1;
        let includer = self.file_name(span.file);
        match self.includes.resolve(&path, angled, &includer) {
            Ok((name, _)) if self.once.contains(&name) => {}
            Ok((name, text)) => {
                let file = self.files.add(name, text);
                if let Some(f) = self.files.get_mut(file) {
                    f.included_from = Some(span);
                }
                self.include_depth += 1;
                self.run_file(file);
                self.include_depth -= 1;
            }
            Err(message) => self.error(span, message),
        }
    }

    /// `#line number "name"`: the line after the directive gets `number`.
    fn line(&mut self, rest: &[Token], span: Span) {
        let tokens = rest.iter().cloned().map(PpToken::new).collect();
        let tokens: Vec<Token> = self.expand(tokens).into_iter().map(|t| t.token).collect();
        let number = tokens
            .first()
            .filter(|t| t.kind == TokenKind::Int && t.text.bytes().all(|b| b.is_ascii_digit()))
            .and_then(|t| t.text.parse::<usize>().ok())
            .filter(|n| (1..=2_147_483_647).contains(n));
        let Some(number) = number else {
            self.error(span, "`#line` needs a line number from 1 to 2147483647");
            return;
        };
        let name = match &tokens[1..] {
            [] => None,
            [t] if t.kind == TokenKind::Str => {
                let quoted = t.text.strip_prefix('"').and_then(|s| s.strip_suffix('"'));
                quoted.map(unescape_name)
            }
            _ => {
                self.error(
                    span,
                    "`#line` takes a line number and a file name in quotes",
                );
                return;
            }
        };
        if let Some(file) = self.files.get_mut(span.file) {
            let end = span.end as usize;
            let next = file.text[end..]
                .find('\n')
                .map_or(file.text.len(), |i| end + i + 1);
            file.set_line(next, number, name);
        }
    }

    /// The condition of an `#if`, `#elif` or one of their `def` and `ndef` forms holds.
    fn branch_condition(&mut self, directive: &str, rest: &[Token], span: Span) -> bool {
        match directive {
            "if" | "elif" => self.condition(rest, span),
            _ => self.defined_name(rest, span) == directive.ends_with("ifdef"),
        }
    }

    /// The name after `#ifdef` or `#ifndef` is a macro.
    fn defined_name(&mut self, rest: &[Token], span: Span) -> bool {
        match rest.first() {
            Some(t) if t.kind == TokenKind::Ident => self.is_defined(&t.text),
            _ => {
                self.error(span, "this directive needs a macro name");
                false
            }
        }
    }

    fn is_defined(&self, name: &str) -> bool {
        self.macros.contains_key(name) || BUILT_IN.contains(&name)
    }

    /// Evaluates `__has_include ( name )` at the start of `rest`. Returns if the
    /// resolver finds the file and the number of tokens used.
    fn has_include(&mut self, rest: &[Token]) -> Option<(bool, usize)> {
        if !rest.get(1)?.is(Punct::LParen) {
            return None;
        }
        let (path, angled, close) = match rest.get(2)? {
            t if t.kind == TokenKind::Str => {
                let path = t.text.strip_prefix('"')?.strip_suffix('"')?;
                (path.to_string(), false, 3)
            }
            t if t.is(Punct::Lt) => {
                let gt = rest.iter().skip(3).position(|t| t.is(Punct::Gt))? + 3;
                (self.angled_name(&rest[2..])?, true, gt + 1)
            }
            _ => return None,
        };
        if !rest.get(close)?.is(Punct::RParen) {
            return None;
        }
        let includer = self.file_name(rest[0].span.file);
        let found = self.includes.resolve(&path, angled, &includer).is_ok();
        Some((found, close + 1))
    }

    /// The file name in `<name>`, from the `<` at the start of `rest`.
    fn angled_name(&self, rest: &[Token]) -> Option<String> {
        let t = rest.first()?;
        if t.expanded_from.is_none() {
            // The name as written: `//` and spaces in it are part of it.
            let text = self.files.get(t.span.file).map_or("", |f| &f.text);
            let line = text.get(t.span.end as usize..).unwrap_or("");
            let line = &line[..line.find('\n').unwrap_or(line.len())];
            line.find('>').map(|end| line[..end].to_string())
        } else {
            rest.iter().position(|t| t.is(Punct::Gt)).map(|close| {
                let mut path = String::new();
                for (i, t) in rest[1..close].iter().enumerate() {
                    if i > 0 && t.space_before {
                        path.push(' ');
                    }
                    path.push_str(&t.text);
                }
                path
            })
        }
    }

    fn file_name(&self, file: FileId) -> String {
        self.files
            .get(file)
            .map(|f| f.name.clone())
            .unwrap_or_default()
    }

    /// The value of `__LINE__` or `__FILE__` at the place of `token`.
    fn built_in(&self, token: &Token) -> Token {
        let site = token.site();
        let (kind, text) = if token.text == "__LINE__" {
            let line = self
                .files
                .get(site.file)
                .map_or(0, |f| f.line_column(site.start).0);
            (TokenKind::Int, line.to_string())
        } else {
            let mut text = String::from("\"");
            let name = self
                .files
                .get(site.file)
                .map_or("", |f| f.name_at(site.start));
            for c in name.chars() {
                if c == '"' || c == '\\' {
                    text.push('\\');
                }
                text.push(c);
            }
            text.push('"');
            (TokenKind::Str, text)
        };
        Token {
            kind,
            text,
            ..token.clone()
        }
    }

    /// Evaluates the expression of an `#if` or `#elif`.
    fn condition(&mut self, rest: &[Token], span: Span) -> bool {
        let mut tokens = Vec::new();
        let mut i = 0;
        while i < rest.len() {
            let t = &rest[i];
            let value = if t.is_word("defined") {
                let (name, used) = match (rest.get(i + 1), rest.get(i + 2), rest.get(i + 3)) {
                    (Some(open), Some(n), Some(close))
                        if open.is(Punct::LParen)
                            && n.kind == TokenKind::Ident
                            && close.is(Punct::RParen) =>
                    {
                        (Some(n), 4)
                    }
                    (Some(n), _, _) if n.kind == TokenKind::Ident => (Some(n), 2),
                    _ => (None, 1),
                };
                let Some(name) = name else {
                    self.error(t.span, "`defined` needs a macro name");
                    return false;
                };
                i += used;
                self.is_defined(&name.text)
            } else if t.is_word("__has_include") {
                let Some((found, used)) = self.has_include(&rest[i..]) else {
                    self.error(
                        t.span,
                        "`__has_include` needs a file name in quotes or `<>`, in parentheses",
                    );
                    return false;
                };
                i += used;
                found
            } else {
                tokens.push(PpToken::new(t.clone()));
                i += 1;
                continue;
            };
            tokens.push(PpToken::new(Token {
                kind: TokenKind::Int,
                text: if value { "1" } else { "0" }.to_string(),
                ..t.clone()
            }));
        }
        let tokens: Vec<Token> = self.expand(tokens).into_iter().map(|t| t.token).collect();
        if tokens.is_empty() {
            self.error(span, "`#if` needs an expression");
            return false;
        }
        let mut eval = Eval::new(&tokens);
        let value = eval.ternary();
        if eval.error.is_none() && eval.pos < tokens.len() {
            eval.error = Some((
                tokens[eval.pos].site(),
                "unexpected token in `#if`".to_string(),
            ));
        }
        match eval.error {
            Some((at, message)) => {
                self.error(at, message);
                false
            }
            None => value.is_true(),
        }
    }

    fn expand(&mut self, input: Vec<PpToken>) -> Vec<PpToken> {
        let mut input: VecDeque<PpToken> = input.into();
        let mut out = Vec::new();
        while let Some(t) = input.pop_front() {
            if self.over_budget {
                // The error is reported: the rest passes through unexpanded.
                out.push(t);
                out.extend(input);
                return out;
            }
            let name = &t.token.text;
            if t.token.kind == TokenKind::Ident && matches!(name.as_str(), "__LINE__" | "__FILE__")
            {
                out.push(PpToken {
                    token: self.built_in(&t.token),
                    hide: t.hide,
                });
                continue;
            }
            let id = match (t.token.kind, self.ids.get(name)) {
                (TokenKind::Ident, Some(id))
                    if self.macros.contains_key(name) && t.hide.binary_search(id).is_err() =>
                {
                    *id
                }
                _ => {
                    out.push(t);
                    continue;
                }
            };
            let mac = Rc::clone(&self.macros[name]);
            let mut site = t.token.site();
            if !self.spend(1 + mac.body.len(), site) {
                continue;
            }
            let (args, hide) = match mac.params {
                None => (Vec::new(), insert(&t.hide, id)),
                Some(params) => {
                    if !input.front().is_some_and(|n| n.token.is(Punct::LParen)) {
                        out.push(t);
                        continue;
                    }
                    let limit = if mac.variadic { params } else { usize::MAX };
                    let Some((mut args, close)) = collect_args(&mut input, limit) else {
                        self.error(
                            site,
                            format!("the call of macro `{name}` has no closing `)`"),
                        );
                        continue;
                    };
                    if params == 0 && args.len() == 1 && args[0].is_empty() {
                        args.clear();
                    }
                    if mac.variadic && args.len() + 1 == params {
                        args.push(Vec::new());
                    }
                    if mac.variadic && args.len() != params {
                        self.error(
                            site,
                            format!(
                                "macro `{name}` takes at least {} argument(s), not {}",
                                params - 1,
                                args.len()
                            ),
                        );
                        continue;
                    }
                    if args.len() != params {
                        self.error(
                            site,
                            format!(
                                "macro `{name}` takes {params} argument(s), not {}",
                                args.len()
                            ),
                        );
                        continue;
                    }
                    // The call is the name through the `)`.
                    site = site.to(close.token.site());
                    (args, insert(&intersect(&t.hide, &close.hide), id))
                }
            };
            let mut body = self.substitute(&mac, &args, &hide, site);
            // The replacement takes over the space before the macro name. An empty
            // replacement gives it to the next token.
            if let Some(first) = body.first_mut() {
                first.token.space_before = t.token.space_before;
            } else if let Some(next) = input.front_mut() {
                next.token.space_before |= t.token.space_before;
            }
            for token in body.into_iter().rev() {
                input.push_front(token);
            }
        }
        out
    }

    /// The body of `mac` with its parameters replaced, `#` and `##` applied.
    fn substitute(
        &mut self,
        mac: &Macro,
        args: &[Vec<PpToken>],
        hide: &[u32],
        site: Span,
    ) -> Vec<PpToken> {
        let param = |i: usize| mac.body_params.get(i).copied().flatten();
        let body = &mac.body;
        let mut out: Vec<PpToken> = Vec::new();
        // The left operand of the next `##` is an empty argument.
        let mut empty_left = false;
        let mut i = 0;
        while i < body.len() {
            if self.over_budget {
                return out;
            }
            let t = &body[i];
            let pasted = body.get(i + 1).is_some_and(|n| n.is(Punct::HashHash));
            let after_paste = i > 0 && body[i - 1].is(Punct::HashHash);
            if t.is(Punct::HashHash) {
                let Some(rhs) = body.get(i + 1) else { break };
                let rhs: Vec<PpToken> = match param(i + 1) {
                    Some(p) => {
                        self.spend(args[p].len(), site);
                        args[p].clone()
                    }
                    None => vec![PpToken::new(from_body(rhs, site))],
                };
                let empty_right = rhs.is_empty();
                if empty_left {
                    out.extend(rhs);
                } else {
                    self.paste(&mut out, rhs, site);
                }
                empty_left &= empty_right;
                i += 2;
                continue;
            }
            empty_left = false;
            if mac.params.is_some()
                && t.is(Punct::Hash)
                && let Some(p) = param(i + 1)
            {
                let bytes = args[p].iter().map(|a| a.token.text.len() + 1).sum();
                if self.spend(bytes, site) {
                    let string = stringify(&args[p], &from_body(t, site));
                    let inside = &string.text[..string.text.len() - 1];
                    let escapes = inside.len() - inside.trim_end_matches('\\').len();
                    if escapes % 2 == 1 {
                        self.error(site, "`#` makes a string that ends in a stray `\\`");
                    }
                    out.push(PpToken::new(string));
                }
                i += 2;
                continue;
            }
            let arg = param(i);
            if let Some(p) = arg
                && !self.spend(args[p].len(), site)
            {
                return out;
            }
            match arg {
                Some(p) if pasted || after_paste => {
                    empty_left = args[p].is_empty();
                    out.extend(args[p].iter().cloned());
                }
                Some(p) => {
                    let mut arg = args[p].clone();
                    if self.expansion_depth < MAX_EXPANSION_DEPTH {
                        self.expansion_depth += 1;
                        arg = self.expand(arg);
                        self.expansion_depth -= 1;
                    } else {
                        self.error(site, "macro arguments are nested too deep");
                    }
                    if let Some(first) = arg.first_mut() {
                        first.token.space_before = t.space_before;
                    }
                    out.extend(arg);
                }
                None => {
                    out.push(PpToken::new(from_body(t, site)));
                }
            }
            i += 1;
        }
        let entries = out.iter().map(|t| t.hide.len() + hide.len()).sum();
        if self.spend(entries, site) {
            for t in &mut out {
                t.hide = union(&t.hide, hide);
            }
        }
        out
    }

    /// Joins the last token of `out` with the first of `rhs`, then appends the rest.
    /// An empty `rhs` leaves `out` as it is.
    fn paste(&mut self, out: &mut Vec<PpToken>, rhs: Vec<PpToken>, site: Span) {
        let mut rhs = rhs.into_iter();
        let Some(right) = rhs.next() else {
            return;
        };
        let Some(left) = out.pop() else {
            out.push(right);
            out.extend(rhs);
            return;
        };
        let text = format!("{}{}", left.token.text, right.token.text);
        self.spend(text.len(), site);
        let mut ignored = Vec::new();
        let relexed = lex(site.file, &text, &mut ignored);
        match relexed.as_slice() {
            [single] if ignored.is_empty() => {
                let mut token = left.token.clone();
                token.kind = single.kind;
                token.text = text;
                token.expanded_from = Some(site);
                out.push(PpToken {
                    token,
                    hide: intersect(&left.hide, &right.hide),
                });
            }
            _ => {
                self.error(
                    site,
                    format!(
                        "pasting `{}` and `{}` does not make one token",
                        left.token.text, right.token.text
                    ),
                );
                out.push(left);
                out.push(right);
            }
        }
        out.extend(rhs);
    }
}

/// Takes `( args )` from the front of `input`. Returns the arguments and the `)`.
/// The commas after the first `limit - 1` stay in the last argument.
fn collect_args(
    input: &mut VecDeque<PpToken>,
    limit: usize,
) -> Option<(Vec<Vec<PpToken>>, PpToken)> {
    input.pop_front();
    let mut args = vec![Vec::new()];
    let mut depth = 1;
    while let Some(t) = input.pop_front() {
        if t.token.is(Punct::LParen) {
            depth += 1;
        } else if t.token.is(Punct::RParen) {
            depth -= 1;
            if depth == 0 {
                return Some((args, t));
            }
        } else if t.token.is(Punct::Comma) && depth == 1 && args.len() < limit {
            args.push(Vec::new());
            continue;
        }
        args.last_mut().expect("never empty").push(t);
    }
    None
}

/// A copy of a macro body token that points at the call `site`.
fn from_body(token: &Token, site: Span) -> Token {
    Token {
        expanded_from: Some(site),
        ..token.clone()
    }
}

/// A file name from a string literal, with `\\` and `\"` made into one character.
fn unescape_name(text: &str) -> String {
    let mut name = String::new();
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        match (c, chars.clone().next()) {
            ('\\', Some(next @ ('\\' | '"'))) => {
                name.push(next);
                chars.next();
            }
            _ => name.push(c),
        }
    }
    name
}

fn stringify(arg: &[PpToken], hash: &Token) -> Token {
    let mut text = String::from("\"");
    for (i, t) in arg.iter().enumerate() {
        if i > 0 && t.token.space_before {
            text.push(' ');
        }
        if matches!(t.token.kind, TokenKind::Str | TokenKind::Char) {
            for c in t.token.text.chars() {
                if c == '"' || c == '\\' {
                    text.push('\\');
                }
                text.push(c);
            }
        } else {
            text.push_str(&t.token.text);
        }
    }
    text.push('"');
    Token {
        kind: TokenKind::Str,
        text,
        ..hash.clone()
    }
}

fn insert(set: &[u32], id: u32) -> Vec<u32> {
    union(set, &[id])
}

fn union(a: &[u32], b: &[u32]) -> Vec<u32> {
    let mut out: Vec<u32> = a.iter().chain(b).copied().collect();
    out.sort_unstable();
    out.dedup();
    out
}

fn intersect(a: &[u32], b: &[u32]) -> Vec<u32> {
    a.iter()
        .copied()
        .filter(|x| b.binary_search(x).is_ok())
        .collect()
}

/// The deepest nesting of an `#if` expression.
const MAX_IF_DEPTH: usize = 64;

/// A value in `#if`: 64 bits, signed or unsigned as in C.
#[derive(Debug, Clone, Copy)]
struct Value {
    bits: u64,
    unsigned: bool,
}

impl Value {
    fn signed(value: i64) -> Value {
        Value {
            bits: value as u64,
            unsigned: false,
        }
    }

    fn truth(value: bool) -> Value {
        Value::signed(i64::from(value))
    }

    fn is_true(self) -> bool {
        self.bits != 0
    }
}

/// Evaluates an integer expression for `#if`. Names that are left are 0.
struct Eval<'a> {
    tokens: &'a [Token],
    pos: usize,
    error: Option<(Span, String)>,
    depth: usize,
    /// Above 0 inside an operand that is not evaluated, such as the right side of
    /// `0 && x`. There a division by zero is not an error.
    skip: usize,
}

impl Eval<'_> {
    fn new(tokens: &[Token]) -> Eval<'_> {
        Eval {
            tokens,
            pos: 0,
            error: None,
            depth: 0,
            skip: 0,
        }
    }

    fn fail(&mut self, message: &str) -> Value {
        if self.error.is_none() {
            let at = self
                .tokens
                .get(self.pos)
                .or(self.tokens.last())
                .map(Token::site);
            if let Some(at) = at {
                self.error = Some((at, message.to_string()));
            }
        }
        self.pos = self.tokens.len();
        Value::signed(0)
    }

    fn eat(&mut self, punct: Punct) -> bool {
        let found = self.tokens.get(self.pos).is_some_and(|t| t.is(punct));
        self.pos += usize::from(found);
        found
    }

    fn nested(&mut self, f: impl FnOnce(&mut Self) -> Value) -> Value {
        if self.depth >= MAX_IF_DEPTH {
            return self.fail("the `#if` expression is nested too deep");
        }
        self.depth += 1;
        let value = f(self);
        self.depth -= 1;
        value
    }

    /// Evaluates `f` as an operand that is not used when `unused` is true.
    fn operand(&mut self, unused: bool, f: impl FnOnce(&mut Self) -> Value) -> Value {
        self.skip += usize::from(unused);
        let value = f(self);
        self.skip -= usize::from(unused);
        value
    }

    fn ternary(&mut self) -> Value {
        let cond = self.binary(0);
        if !self.eat(Punct::Question) {
            return cond;
        }
        self.nested(|e| {
            let a = e.operand(!cond.is_true(), Self::ternary);
            if !e.eat(Punct::Colon) {
                return e.fail("expected `:` in `#if`");
            }
            let b = e.operand(cond.is_true(), Self::ternary);
            let chosen = if cond.is_true() { a } else { b };
            Value {
                bits: chosen.bits,
                unsigned: a.unsigned || b.unsigned,
            }
        })
    }

    fn binary(&mut self, min: u8) -> Value {
        let mut lhs = self.unary();
        loop {
            let Some(TokenKind::Punct(op)) = self.tokens.get(self.pos).map(|t| t.kind) else {
                return lhs;
            };
            let Some(level) = binary_level(op) else {
                return lhs;
            };
            if level < min {
                return lhs;
            }
            self.pos += 1;
            let unused = match op {
                Punct::AndAnd => !lhs.is_true(),
                Punct::OrOr => lhs.is_true(),
                _ => false,
            };
            let rhs = self.operand(unused, |e| e.binary(level + 1));
            lhs = match self.apply(op, lhs, rhs) {
                Some(value) => value,
                None => return self.fail("division by zero in `#if`"),
            };
        }
    }

    /// Applies a binary operator; `None` is a division by zero in a used operand.
    fn apply(&self, op: Punct, a: Value, b: Value) -> Option<Value> {
        let unsigned = a.unsigned || b.unsigned;
        let number = |bits: u64| Value { bits, unsigned };
        let order = if unsigned {
            a.bits.cmp(&b.bits)
        } else {
            (a.bits as i64).cmp(&(b.bits as i64))
        };
        let shift = b.bits.min(63) as u32;
        Some(match op {
            Punct::OrOr => Value::truth(a.is_true() || b.is_true()),
            Punct::AndAnd => Value::truth(a.is_true() && b.is_true()),
            Punct::Pipe => number(a.bits | b.bits),
            Punct::Caret => number(a.bits ^ b.bits),
            Punct::Amp => number(a.bits & b.bits),
            Punct::EqEq => Value::truth(a.bits == b.bits),
            Punct::NotEq => Value::truth(a.bits != b.bits),
            Punct::Lt => Value::truth(order.is_lt()),
            Punct::Gt => Value::truth(order.is_gt()),
            Punct::LtEq => Value::truth(order.is_le()),
            Punct::GtEq => Value::truth(order.is_ge()),
            Punct::Shl => Value {
                bits: a.bits << shift,
                ..a
            },
            Punct::Shr if a.unsigned => Value {
                bits: a.bits >> shift,
                ..a
            },
            Punct::Shr => Value {
                bits: ((a.bits as i64) >> shift) as u64,
                ..a
            },
            Punct::Plus => number(a.bits.wrapping_add(b.bits)),
            Punct::Minus => number(a.bits.wrapping_sub(b.bits)),
            Punct::Star => number(a.bits.wrapping_mul(b.bits)),
            Punct::Slash | Punct::Percent if b.bits == 0 => {
                return (self.skip > 0).then_some(number(0));
            }
            Punct::Slash if unsigned => number(a.bits / b.bits),
            Punct::Slash => number((a.bits as i64).wrapping_div(b.bits as i64) as u64),
            _ if unsigned => number(a.bits % b.bits),
            _ => number((a.bits as i64).wrapping_rem(b.bits as i64) as u64),
        })
    }

    fn unary(&mut self) -> Value {
        self.nested(Self::unary_inner)
    }

    fn unary_inner(&mut self) -> Value {
        let Some(t) = self.tokens.get(self.pos) else {
            return self.fail("`#if` ends too early");
        };
        self.pos += 1;
        match t.kind {
            TokenKind::Punct(Punct::Minus) => {
                let v = self.unary();
                Value {
                    bits: v.bits.wrapping_neg(),
                    ..v
                }
            }
            TokenKind::Punct(Punct::Plus) => self.unary(),
            TokenKind::Punct(Punct::Bang) => Value::truth(!self.unary().is_true()),
            TokenKind::Punct(Punct::Tilde) => {
                let v = self.unary();
                Value { bits: !v.bits, ..v }
            }
            TokenKind::Punct(Punct::LParen) => {
                // As in C++, a comma is an operator inside parentheses only.
                let mut v = self.ternary();
                while self.eat(Punct::Comma) {
                    v = self.ternary();
                }
                if self.eat(Punct::RParen) {
                    v
                } else {
                    self.fail("expected `)` in `#if`")
                }
            }
            TokenKind::Int => match parse_int(&t.text) {
                Some((bits, unsigned)) => Value { bits, unsigned },
                None => {
                    self.pos -= 1;
                    self.fail("a bad integer in `#if`")
                }
            },
            TokenKind::Char => match char_value(&t.text) {
                Some(code) => Value::signed(i64::from(code)),
                None => {
                    self.pos -= 1;
                    self.fail("a bad character literal in `#if`")
                }
            },
            TokenKind::Ident => Value::signed(0),
            _ => {
                self.pos -= 1;
                self.fail("unexpected token in `#if`")
            }
        }
    }
}

fn binary_level(op: Punct) -> Option<u8> {
    Some(match op {
        Punct::OrOr => 0,
        Punct::AndAnd => 1,
        Punct::Pipe => 2,
        Punct::Caret => 3,
        Punct::Amp => 4,
        Punct::EqEq | Punct::NotEq => 5,
        Punct::Lt | Punct::Gt | Punct::LtEq | Punct::GtEq => 6,
        Punct::Shl | Punct::Shr => 7,
        Punct::Plus | Punct::Minus => 8,
        Punct::Star | Punct::Slash | Punct::Percent => 9,
        _ => return None,
    })
}

/// The code of a character literal that holds one character or escape.
fn char_value(text: &str) -> Option<u32> {
    let inner = text.strip_prefix('\'')?.strip_suffix('\'')?;
    let mut chars = inner.chars();
    let value = match chars.next()? {
        '\\' => match chars.next()? {
            'n' => 10,
            't' => 9,
            'v' => 11,
            'b' => 8,
            'r' => 13,
            'f' => 12,
            'a' => 7,
            c @ ('\\' | '?' | '\'' | '"') => u32::from(c),
            'x' => {
                let digits = chars.as_str();
                if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_hexdigit()) {
                    return None;
                }
                return u32::from_str_radix(digits, 16).ok();
            }
            c @ '0'..='7' => {
                let rest = chars.as_str();
                let n = rest
                    .bytes()
                    .take(2)
                    .take_while(|b| (b'0'..=b'7').contains(b))
                    .count();
                chars = rest[n..].chars();
                u32::from_str_radix(&format!("{c}{}", &rest[..n]), 8).ok()?
            }
            _ => return None,
        },
        c => u32::from(c),
    };
    chars.as_str().is_empty().then_some(value)
}

/// Parses a decimal, hex or octal integer with an optional `u` or `l` suffix.
/// Returns its bits and if it is unsigned: a `u` suffix, or too large for `i64`.
pub(crate) fn parse_int(text: &str) -> Option<(u64, bool)> {
    let digits = text.trim_end_matches(['u', 'U', 'l', 'L']);
    let suffix = &text[digits.len()..];
    let value = if let Some(hex) = digits
        .strip_prefix("0x")
        .or_else(|| digits.strip_prefix("0X"))
    {
        u64::from_str_radix(hex, 16).ok()?
    } else if digits.len() > 1 && digits.starts_with('0') {
        u64::from_str_radix(&digits[1..], 8).ok()?
    } else {
        digits.parse::<u64>().ok()?
    };
    Some((
        value,
        suffix.contains(['u', 'U']) || value > i64::MAX as u64,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run_with(text: &str, includes: &mut dyn IncludeResolver) -> (String, Vec<Diagnostic>) {
        let mut files = SourceFiles::default();
        let main = files.add("main", text);
        let mut d = Vec::new();
        let tokens = preprocess(&mut files, main, &[], includes, &mut d);
        let text: Vec<&str> = tokens.iter().map(|t| t.text.as_str()).collect();
        (text.join(" "), d)
    }

    fn run(text: &str) -> String {
        let (out, d) = run_with(text, &mut NoIncludes);
        assert!(d.is_empty(), "{d:?}");
        out
    }

    fn errors(text: &str) -> Vec<String> {
        run_with(text, &mut NoIncludes)
            .1
            .into_iter()
            .map(|d| d.message)
            .collect()
    }

    #[test]
    fn object_like_macros_expand_and_rescan() {
        assert_eq!(
            run("#define sat saturate\n#define X sat(Y)\n#define Y 2\nX;"),
            "saturate ( 2 ) ;"
        );
    }

    #[test]
    fn a_recursive_macro_stops_at_its_own_name() {
        assert_eq!(run("#define a a + b\n#define b a\na"), "a + a");
    }

    #[test]
    fn function_like_macros_take_arguments_over_lines() {
        let out = run("#define MAD(a, b, c) ((a) * (b) + (c))\nMAD(x,\n f(1, 2), 3)");
        assert_eq!(out, "( ( x ) * ( f ( 1 , 2 ) ) + ( 3 ) )");
    }

    #[test]
    fn a_function_like_macro_without_parentheses_is_a_name() {
        assert_eq!(run("#define F(x) x\nF + F(1)"), "F + 1");
    }

    #[test]
    fn a_continuation_between_the_name_and_the_parenthesis_keeps_a_function_like_macro() {
        assert_eq!(run("#define F\\\n(x) x + 1\nF(2)"), "2 + 1");
    }

    #[test]
    fn a_space_before_the_parenthesis_makes_an_object_like_macro() {
        assert_eq!(run("#define F (x)\nF(1)"), "( x ) ( 1 )");
    }

    #[test]
    fn arguments_are_expanded_before_substitution() {
        assert_eq!(run("#define ONE 1\n#define ID(x) x\nID(ONE)"), "1");
    }

    #[test]
    fn stringify_and_paste() {
        assert_eq!(run("#define S(x) #x\nS(a  +\"q\")"), r#""a +\"q\"""#);
        assert_eq!(
            run("#define CAT(a, b) a ## b\nCAT(float, 4) CAT(x, ) CAT(, y)"),
            "float4 x y"
        );
        assert_eq!(
            run("#define ONE 1\n#define CAT(a, b) a ## b\nCAT(ONE, 2)"),
            "ONE2"
        );
    }

    #[test]
    fn a_pasted_token_hides_only_the_macros_both_halves_hide() {
        // `f` came out of `foo`, `oo` did not: the pasted `foo` expands again,
        // inside `CAT`, so its `CAT` stays a name.
        let text = "#define CAT(a, b) a ## b\n#define foo CAT(f,\nfoo oo) oo)";
        assert_eq!(run(text), "CAT ( f , oo )");
    }

    #[test]
    fn a_hash_without_a_parameter_in_a_function_like_macro_is_an_error() {
        let e = errors("#define F(x) # 1\n#define G(x) x #\nF(2) G(2)");
        assert_eq!(e.len(), 2, "{e:?}");
        assert!(e[0].contains("`#` must be followed by a macro parameter"));
        assert_eq!(run("#define H # 1\nH"), "# 1");
    }

    #[test]
    fn stringifying_a_final_stray_backslash_is_an_error() {
        assert_eq!(errors("#define S(x) #x\nS(a \\)").len(), 1);
        assert_eq!(
            run("#define S(x) #x\nS(\\ a) S(\"\\\\\")"),
            r#""\ a" "\"\\\\\"""#
        );
    }

    #[test]
    fn a_bad_paste_is_an_error() {
        assert_eq!(errors("#define CAT(a, b) a ## b\nCAT(+, /)").len(), 1);
    }

    #[test]
    fn conditional_blocks() {
        let text = "#if 0\na\n#elif 1 + 1 == 2\nb\n#else\nc\n#endif\n#ifdef B\nd\n#endif\n#define B\n#ifndef B\ne\n#else\nf\n#endif";
        assert_eq!(run(text), "b f");
    }

    #[test]
    fn nested_conditionals_in_a_skipped_block_stay_skipped() {
        assert_eq!(
            run("#if 0\n#if 1\na\n#else\nb\n#endif\n#elif 1\nc\n#endif"),
            "c"
        );
    }

    #[test]
    fn defined_and_operators_in_if() {
        let text = "#define A 3\n#if defined(A) && !defined B && (A << 2) == 12 && -1 < 0 && 1 ? 0x10 % 7 == 2 : 0\nyes\n#endif";
        assert_eq!(run(text), "yes");
        assert_eq!(
            run("#if UNKNOWN\nno\n#endif\n#if 010 == 8\nyes\n#endif"),
            "yes"
        );
    }

    #[test]
    fn skipped_blocks_ignore_unknown_directives_and_bad_code() {
        assert_eq!(run("#if 0\n#bogus\n#define F(\n#endif\nok"), "ok");
    }

    #[test]
    fn directive_errors_are_reported() {
        assert_eq!(errors("#if 1\na").len(), 1);
        assert_eq!(errors("#endif").len(), 1);
        assert_eq!(errors("#if 1 / 0\n#endif").len(), 1);
        assert_eq!(errors("#if\n#endif").len(), 1);
        assert_eq!(errors("#bogus").len(), 1);
        assert_eq!(errors("#error stop here"), ["#error stop here"]);
        assert_eq!(errors("#if 1\n#else\n#else\n#endif").len(), 1);
        assert_eq!(errors("#define F(a) a\nF(1, 2)").len(), 1);
        assert_eq!(errors("#define F(a) a\nF(1").len(), 1);
    }

    #[test]
    fn variadic_macros_take_the_rest_of_the_arguments_with_their_commas() {
        assert_eq!(
            run("#define F(fmt, ...) g(fmt, __VA_ARGS__)\nF(a, b, (c, d), e)"),
            "g ( a , b , ( c , d ) , e )"
        );
        assert_eq!(
            run("#define G(...) [__VA_ARGS__]\nG() G(1) G(1,2)"),
            "[ ] [ 1 ] [ 1 , 2 ]"
        );
        assert_eq!(
            run("#define S(...) #__VA_ARGS__\nS(a,b ,  c)"),
            "\"a,b , c\""
        );
        assert_eq!(run("#define F(x, ...) x __VA_ARGS__\nF(1) F()"), "1");
        assert_eq!(
            run("#define F(x, ...) x\n#define F(x, ...) x\n#define H(...) 1\nH"),
            "H"
        );
    }

    #[test]
    fn va_args_outside_a_variadic_macro_is_an_error() {
        assert_eq!(errors("#define F(x) __VA_ARGS__").len(), 1);
        assert_eq!(errors("#define A __VA_ARGS__").len(), 1);
        assert_eq!(errors("#define F(__VA_ARGS__) 1").len(), 1);
        assert_eq!(errors("#define __VA_ARGS__ 1").len(), 1);
        assert_eq!(errors("x __VA_ARGS__ y").len(), 1);
        assert_eq!(errors("#define F(..., x) x").len(), 1);
        assert_eq!(errors("#define F(x, y, ...) x\nF(1)").len(), 1);
        let (_, d) = run_with("#define F(x, ...) x\n#define F(x) x", &mut NoIncludes);
        assert_eq!(d.len(), 1, "{d:?}");
    }

    #[test]
    fn line_and_pragma_add_no_tokens_and_undef_removes() {
        assert_eq!(
            run("#pragma warning(disable: 1)\n#line 10\n#define A 1\n#undef A\nA"),
            "A"
        );
    }

    #[test]
    fn line_sets_the_line_and_file_of_later_tokens() {
        let mut files = SourceFiles::default();
        let text = "a\n#line 10\nb __LINE__\n#line 20 \"g\\\\en.hlsl\"\n__LINE__ __FILE__\n\n#line 30\n__FILE__";
        let main = files.add("main", text);
        let mut d = Vec::new();
        let tokens = preprocess(&mut files, main, &[], &mut NoIncludes, &mut d);
        assert!(d.is_empty(), "{d:?}");
        let texts: Vec<&str> = tokens.iter().map(|t| t.text.as_str()).collect();
        assert_eq!(
            texts,
            ["a", "b", "10", "20", r#""g\\en.hlsl""#, r#""g\\en.hlsl""#]
        );
        let at = |i: usize| files.location(tokens[i].span);
        assert_eq!(
            [at(0), at(1), at(3), at(5)],
            [
                "main:1:1",
                "main:10:1",
                r"g\en.hlsl:20:1",
                r"g\en.hlsl:30:1"
            ]
        );
    }

    #[test]
    fn a_line_number_can_come_from_a_macro_and_bad_forms_are_errors() {
        assert_eq!(run("#define N 7\n#line N\n__LINE__"), "7");
        assert_eq!(run("#if 0\n#line x\n#endif"), "");
        for text in [
            "#line",
            "#line x",
            "#line 0",
            "#line 2147483648",
            "#line 0x10",
            "#line 1 x",
            "#line 1 \"a\" 2",
        ] {
            assert_eq!(errors(text).len(), 1, "{text}");
        }
    }

    #[test]
    fn tokens_from_a_macro_point_at_the_call() {
        let mut files = SourceFiles::default();
        let main = files.add("main", "#define X a + b\n  X");
        let mut d = Vec::new();
        let tokens = preprocess(&mut files, main, &[], &mut NoIncludes, &mut d);
        assert!(tokens.iter().all(|t| t.site() == Span::new(main, 18, 19)));
        assert_eq!(files.text(tokens[0].span), "a");
    }

    #[test]
    fn exponential_macros_stop_at_the_token_limit() {
        let mut text = String::from("#define m0 x x\n");
        for i in 1..30 {
            text.push_str(&format!("#define m{i} m{} m{}\n", i - 1, i - 1));
        }
        text.push_str("m29");
        let (_, d) = run_with(&text, &mut NoIncludes);
        assert!(d.iter().any(|d| d.message.contains("more than")));
    }

    #[test]
    fn a_macro_call_keeps_the_space_before_it() {
        let text = "#define S(x) #x\n#define STR(x) S(x)\n#define X a\nSTR(float X) STR(X+X)";
        assert_eq!(run(text), r#""float a" "a+a""#);
    }

    #[test]
    fn an_empty_expansion_keeps_the_space_before_the_call() {
        let text = "#define E()\n#define S(x) #x\n#define STR(x) S(x)\nSTR(a E()b) STR(a E() b)";
        assert_eq!(run(text), r#""a b" "a b""#);
    }

    #[test]
    fn every_token_from_a_macro_points_at_the_whole_call() {
        let mut files = SourceFiles::default();
        let text = "#define S(x) #x\n#define V(p) p ## value\n#define F(a) a ## y\nS(b) V() F()";
        let main = files.add("main", text);
        let mut d = Vec::new();
        let tokens = preprocess(&mut files, main, &[], &mut NoIncludes, &mut d);
        assert!(d.is_empty(), "{d:?}");
        let sites: Vec<&str> = tokens.iter().map(|t| files.text(t.site())).collect();
        assert_eq!(sites, ["S(b)", "V()", "F()"]);
    }

    #[test]
    fn expensive_expansions_stop_at_the_work_budget() {
        let hides: String = (1..=30_000)
            .map(|i| format!("#define M{i} M{} y\n", i - 1))
            .collect();
        let inputs = [
            format!("#define F(x) x x\n{}1{}", "F(".repeat(40), ")".repeat(40)),
            format!(
                "#define S(x){}\nS({})",
                " #x".repeat(100_000),
                "a ".repeat(100_000)
            ),
            format!(
                "#define P a{}\n{}",
                "##a".repeat(20_000),
                "P ".repeat(50_000)
            ),
            format!(
                "#define E\n#define F(x){}\nF({})",
                " x".repeat(200_000),
                "E ".repeat(200_000)
            ),
            format!("#define M0 x\n{hides}M30000"),
        ];
        for text in inputs {
            let (_, d) = run_with(&text, &mut NoIncludes);
            assert!(
                d.iter().any(|d| d.message.contains("more than")),
                "{text:.50}"
            );
        }
    }

    #[test]
    fn a_macro_with_many_parameters_expands_in_linear_time() {
        let n = 20_000;
        let params: Vec<String> = (0..n).map(|i| format!("p{i}")).collect();
        let text = format!(
            "#define F({}) {}\nF({}1)",
            params.join(","),
            "y ".repeat(100_000),
            ",".repeat(n - 1)
        );
        let (out, d) = run_with(&text, &mut NoIncludes);
        assert!(d.is_empty(), "{d:?}");
        assert_eq!(out.len(), "y ".repeat(100_000).len() - 1);
        assert_eq!(errors("#define F(a, a) a").len(), 1);
    }

    #[test]
    fn deep_argument_nesting_does_not_overflow_the_stack() {
        let depth = 5_000;
        let text = format!(
            "#define F(x) x\n{}1{}",
            "F(".repeat(depth),
            ")".repeat(depth)
        );
        let (_, d) = run_with(&text, &mut NoIncludes);
        assert!(d.iter().any(|d| d.message.contains("nested too deep")));
    }

    struct Files;

    impl IncludeResolver for Files {
        fn resolve(
            &mut self,
            path: &str,
            angled: bool,
            includer: &str,
        ) -> Result<(String, String), String> {
            match (path, angled) {
                ("common.h", false) => Ok((path.into(), format!("#define FROM \"{includer}\"\n"))),
                ("loop.h", true) => Ok((path.into(), "#include <loop.h>\n".into())),
                ("once.h", false) => Ok((path.into(), "#pragma once\nx\n".into())),
                ("sys.h" | "my dir//sys.h", true) => Ok((path.into(), "sys\n".into())),
                ("twice.h", false) => Ok((
                    path.into(),
                    "#include \"twice.h\"\n#include \"twice.h\"\n".into(),
                )),
                _ => Err(format!("no file {path}")),
            }
        }
    }

    #[test]
    fn includes_go_through_the_resolver() {
        let (out, d) = run_with("#include \"common.h\"\nFROM", &mut Files);
        assert!(d.is_empty(), "{d:?}");
        assert_eq!(out, "\"main\"");
        let (_, d) = run_with("#include <loop.h>", &mut Files);
        assert!(d.iter().any(|d| d.message.contains("nested more than")));
        assert_eq!(errors("#include \"x.h\"").len(), 1);
        // A header that includes itself twice would open 2^32 files.
        let (_, d) = run_with("#include \"twice.h\"", &mut Files);
        let count = d
            .iter()
            .filter(|d| d.message.contains("files are included"))
            .count();
        assert_eq!(count, 1, "{:?}", d.len());
    }

    #[test]
    fn an_include_name_from_a_macro_is_expanded() {
        let text = "#define H \"common.h\"\n#define S <sys.h>\n#include H\n#include S\nFROM";
        let (out, d) = run_with(text, &mut Files);
        assert!(d.is_empty(), "{d:?}");
        assert_eq!(out, "sys \"main\"");
    }

    #[test]
    fn an_angled_include_name_keeps_its_text_as_written() {
        let (out, d) = run_with("#include <my dir//sys.h> // note\n", &mut Files);
        assert!(d.is_empty(), "{d:?}");
        assert_eq!(out, "sys");
        assert_eq!(errors("#include <sys.h").len(), 1);
    }

    #[test]
    fn has_include_asks_the_resolver() {
        let text = "#if __has_include(\"common.h\") && !__has_include(\"x.h\") && __has_include(<sys.h>) && !__has_include(<common.h>)\nyes\n#endif";
        let (out, d) = run_with(text, &mut Files);
        assert!(d.is_empty(), "{d:?}");
        assert_eq!(out, "yes");
        let (out, d) = run_with(
            "#define sys x\n#if __has_include(<sys.h>)\nyes\n#endif",
            &mut Files,
        );
        assert!(d.is_empty(), "{d:?}");
        assert_eq!(out, "yes");
        for text in [
            "#if __has_include(x)\n#endif",
            "#if __has_include\n#endif",
            "#if __has_include(\"x.h\"\n#endif",
            "#if __has_include(<x.h)\n#endif",
        ] {
            assert_eq!(errors(text).len(), 1, "{text}");
        }
    }

    #[test]
    fn a_header_with_pragma_once_is_included_only_once() {
        let (out, d) = run_with("#include \"once.h\"\n#include \"once.h\"\ny", &mut Files);
        assert!(d.is_empty(), "{d:?}");
        assert_eq!(out, "x y");
    }

    #[test]
    fn predefined_macros() {
        let mut files = SourceFiles::default();
        let main = files.add("main", "LEVEL");
        let mut d = Vec::new();
        let defines = [("LEVEL".to_string(), "3".to_string())];
        let tokens = preprocess(&mut files, main, &defines, &mut NoIncludes, &mut d);
        assert_eq!(tokens[0].text, "3");
    }

    #[test]
    fn integers_in_if() {
        assert_eq!(parse_int("0x1fU"), Some((31, true)));
        assert_eq!(parse_int("017"), Some((15, false)));
        assert_eq!(parse_int("0"), Some((0, false)));
        assert_eq!(parse_int("0xFFFFFFFFFFFFFFFF"), Some((u64::MAX, true)));
        assert_eq!(parse_int("9z"), None);
    }

    #[test]
    fn logical_operators_and_the_conditional_short_circuit() {
        let text = "#if defined(N) && 100 / N > 2\nno\n#elif 1 || 1 / 0\nyes\n#endif\n#if 1 ? 2 : 1 % 0\nyes\n#endif";
        assert_eq!(run(text), "yes yes");
        assert_eq!(errors("#if 1 && 1 / 0\n#endif").len(), 1);
    }

    #[test]
    fn unsigned_operands_make_unsigned_arithmetic() {
        assert_eq!(run("#if -1 > 0u\nyes\n#endif"), "yes");
        assert_eq!(run("#if 0xFFFFFFFFFFFFFFFF > 0\nyes\n#endif"), "yes");
        assert_eq!(run("#if -1 > 0\nno\n#endif"), "");
        assert_eq!(
            run("#if (0u - 1) >> 63 == 1 && -2 >> 1 == -1\nyes\n#endif"),
            "yes"
        );
        assert_eq!(
            run("#if -7 / 2 == -3 && -7 % 2 == -1 && 1 << 99 != 0\nyes\n#endif"),
            "yes"
        );
    }

    #[test]
    fn a_comma_in_parentheses_in_if_gives_its_right_operand() {
        assert_eq!(
            run("#if (0, 2) == 2 && (1, 0 ? 0 : 3) == 3\nyes\n#endif"),
            "yes"
        );
        assert_eq!(errors("#if 1, 2\n#endif").len(), 1);
    }

    #[test]
    fn a_macro_redefined_with_a_different_body_is_a_warning() {
        let (out, d) = run_with("#define A 1\n#define A 2\nA", &mut NoIncludes);
        assert_eq!(out, "2");
        assert_eq!(d.len(), 1, "{d:?}");
        assert_eq!(d[0].severity, crate::Severity::Warning);
        let (_, d) = run_with("#define F(x) x\n#define F(y) y", &mut NoIncludes);
        assert_eq!(d.len(), 1, "{d:?}");
        assert_eq!(
            run("#define A 1 + 2\n#define A 1  /* */ +  2\n#define F(x) x\n#define F(x) x\nA"),
            "1 + 2"
        );
    }

    #[test]
    fn a_line_break_in_a_predefined_value_stays_in_the_value() {
        let mut files = SourceFiles::default();
        let main = files.add("main", "LEVEL X");
        let mut d = Vec::new();
        let defines = [("LEVEL".to_string(), "1\r\n#define X 2".to_string())];
        let tokens = preprocess(&mut files, main, &defines, &mut NoIncludes, &mut d);
        assert!(d.is_empty(), "{d:?}");
        let text: Vec<&str> = tokens.iter().map(|t| t.text.as_str()).collect();
        assert_eq!(text, ["1", "#", "define", "X", "2", "X"]);
    }

    #[test]
    fn deep_if_expressions_are_an_error_not_a_crash() {
        let n = 100_000;
        for expr in [
            format!("{}1{}", "(".repeat(n), ")".repeat(n)),
            format!("{}1", "- ".repeat(n)),
            format!("{}1{}", "1 ? ".repeat(n), " : 1".repeat(n)),
        ] {
            let e = errors(&format!("#if {expr}\n#endif"));
            assert!(e.iter().any(|m| m.contains("nested too deep")), "{e:?}");
        }
    }

    #[test]
    fn an_unclosed_include_name_is_an_error_not_a_panic() {
        for text in ["#include \"é", "#include \"é\n", "#include \""] {
            assert!(!errors(text).is_empty(), "{text}");
        }
    }

    #[test]
    fn line_and_file_give_the_place_of_the_expansion() {
        assert_eq!(
            run("a __LINE__\n#define L __LINE__ __FILE__\nb\nL"),
            "a 1 b 4 \"main\""
        );
        assert_eq!(run("#define F(x) __LINE__ x\n\nF(\n1)"), "3 1");
        assert_eq!(run("#if __LINE__ == 1\nyes\n#endif"), "yes");
        let text = "#if defined(__LINE__) && defined __FILE__ && defined(__has_include)\nyes\n#endif\n#ifdef __LINE__\nyes\n#endif";
        assert_eq!(run(text), "yes yes");
    }

    #[test]
    fn the_file_name_is_a_string_with_escapes() {
        let mut files = SourceFiles::default();
        let main = files.add(r#"C:\dir\"a".hlsl"#, "__FILE__");
        let mut d = Vec::new();
        let tokens = preprocess(&mut files, main, &[], &mut NoIncludes, &mut d);
        assert!(d.is_empty(), "{d:?}");
        assert_eq!(tokens[0].kind, TokenKind::Str);
        assert_eq!(tokens[0].text, r#""C:\\dir\\\"a\".hlsl""#);
    }

    #[test]
    fn defining_or_undefining_a_built_in_macro_is_an_error() {
        let (out, d) = run_with(
            "#define __LINE__ 7\n#undef __FILE__\n__LINE__",
            &mut NoIncludes,
        );
        assert_eq!(d.len(), 2, "{d:?}");
        assert_eq!(out, "3");
        assert_eq!(errors("#define __has_include(x) 1").len(), 1);
    }

    #[test]
    fn elifdef_and_elifndef_choose_a_branch_like_elif() {
        let text = "#define B\n#if 0\na\n#elifdef A\nb\n#elifdef B\nc\n#elifndef B\nd\n#endif\n#ifdef B\ne\n#elifndef A\nf\n#endif\n#if 0\n#elifndef A\ng\n#endif\n#if 0\n#if 1\n#elifdef B\nh\n#endif\n#endif";
        assert_eq!(run(text), "c e g");
        assert_eq!(errors("#elifdef A").len(), 1);
        assert_eq!(errors("#if 1\n#else\n#elifndef A\n#endif").len(), 1);
        assert_eq!(errors("#if 0\n#elifdef\n#endif").len(), 1);
    }

    #[test]
    fn the_warning_directive_is_a_warning_with_its_text() {
        let text = "#warning check  this (now)\nx\n#if 0\n#warning skipped\n#endif";
        let (out, d) = run_with(text, &mut NoIncludes);
        assert_eq!(out, "x");
        assert_eq!(d.len(), 1, "{d:?}");
        assert_eq!(d[0].severity, crate::Severity::Warning);
        assert_eq!(d[0].message, "#warning check  this (now)");
    }

    #[test]
    fn character_literals_in_if_have_their_character_code() {
        let text = r"#if 'a' == 97 && '\n' == 10 && '\x41' == 65 && '\101' == 65 && '\'' == 39 && 'é' == 233
yes
#endif";
        assert_eq!(run(text), "yes");
        assert_eq!(errors("#if 'ab'\n#endif").len(), 1);
        assert_eq!(
            errors(
                r"#if '\q'
#endif"
            )
            .len(),
            1
        );
    }

    #[test]
    fn character_literals_pass_through_and_stringify_with_escapes() {
        assert_eq!(run("x = 'a';"), "x = 'a' ;");
        assert_eq!(
            run(r#"#define S(x) #x
S('"' '\\')"#),
            r#""'\"' '\\\\'""#
        );
    }

    #[test]
    fn the_error_directive_keeps_the_text_as_written() {
        assert_eq!(
            errors("#error unsupported: x-y  (now)"),
            ["#error unsupported: x-y  (now)"]
        );
        assert_eq!(errors("#error"), ["#error"]);
    }
}
