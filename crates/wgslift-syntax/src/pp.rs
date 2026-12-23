//! The C-style preprocessor: macros, conditional blocks and includes.
//!
//! Macro expansion uses hide sets: a token that came out of macro `M` is never
//! expanded as `M` again, so recursive macros stop.

use std::collections::{HashMap, HashSet, VecDeque};
use std::fmt;
use std::iter::Peekable;
use std::rc::Rc;

use crate::diagnostic::Diagnostic;
use crate::lexer::{Punct, Token, TokenKind, is_valid_number, lex, lex_lines};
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
/// Macros whose value depends on the place where they are used.
const BUILT_IN: [&str; 4] = ["__LINE__", "__FILE__", "__COUNTER__", "__has_include"];
/// Macros that DXC defines before the source.
const DXC_DEFINES: [(&str, &str); 2] = [("__HLSL_VERSION", "2021"), ("__hlsl_dx_compiler", "1")];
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

impl fmt::Debug for dyn IncludeResolver + '_ {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("IncludeResolver")
    }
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

/// A file that is being read.
struct Source {
    tokens: Peekable<std::vec::IntoIter<Token>>,
    /// The `#if` blocks that are open.
    conds: Vec<Cond>,
}

/// Runs the preprocessor on `main` with the C++ rules and returns the tokens for
/// the parser.
pub fn preprocess(
    files: &mut SourceFiles,
    main: FileId,
    defines: &[(String, String)],
    includes: &mut dyn IncludeResolver,
    diagnostics: &mut Vec<Diagnostic>,
) -> Vec<Token> {
    preprocess_files(files, &[main], defines, false, includes, diagnostics)
}

/// Runs the preprocessor on `sources` in order, with one macro table, and returns
/// the tokens of all of them for the parser. `fxc` is [`crate::Options::fxc`].
pub fn preprocess_files(
    files: &mut SourceFiles,
    sources: &[FileId],
    defines: &[(String, String)],
    fxc: bool,
    includes: &mut dyn IncludeResolver,
    diagnostics: &mut Vec<Diagnostic>,
) -> Vec<Token> {
    let mut pp = Preprocessor {
        files,
        includes,
        fxc,
        macros: HashMap::new(),
        ids: HashMap::new(),
        recursive: HashMap::new(),
        in_bodies: HashSet::new(),
        sources: Vec::new(),
        out: Vec::new(),
        diagnostics,
        included: 0,
        once: HashSet::new(),
        row_major: None,
        counter: 0,
        in_condition: false,
        expansion_depth: 0,
        work: 0,
        over_budget: false,
    };
    let dxc = DXC_DEFINES
        .iter()
        .filter(|(name, _)| !fxc && defines.iter().all(|(d, _)| d != name));
    let predefined = dxc.copied();
    for (name, value) in predefined.chain(defines.iter().map(|(n, v)| (&**n, &**v))) {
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
    fxc: bool,
    macros: HashMap<String, Rc<Macro>>,
    ids: HashMap<String, u32>,
    /// The answers of `reaches_itself` for the macros as they are defined now.
    recursive: HashMap<String, bool>,
    /// The names in the bodies of the macros so far, with the rules of FXC.
    in_bodies: HashSet<String>,
    /// The open files, the innermost last.
    sources: Vec<Source>,
    out: Vec<Token>,
    diagnostics: &'a mut Vec<Diagnostic>,
    /// Files included so far, counting repeats.
    included: usize,
    /// The names of the files that had `#pragma once`.
    once: HashSet<String>,
    /// The matrix layout that `#pragma pack_matrix` set.
    row_major: Option<bool>,
    /// The next value of `__COUNTER__`.
    counter: usize,
    /// The tokens of an `#if` are being expanded.
    in_condition: bool,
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

    fn open(&mut self, file: FileId) {
        let tokens = match self.files.get(file) {
            Some(f) => lex_lines(file, &f.text, !self.fxc, self.diagnostics),
            None => Vec::new(),
        };
        self.sources.push(Source {
            tokens: tokens.into_iter().peekable(),
            conds: Vec::new(),
        });
    }

    fn run_file(&mut self, file: FileId) {
        self.open(file);
        while let Some(start) = self.next_line() {
            // Only what comes from the first macro name on needs a copy.
            let line = &self.out[start..];
            if let Some(first) = line.iter().position(|t| self.can_expand(t)) {
                let rest = self.out.split_off(start + first);
                let expanded = self.expand(rest.into_iter().map(PpToken::new).collect(), true);
                self.out.extend(expanded.into_iter().map(|t| t.token));
            }
        }
    }

    /// `expand` can change the token or the ones after it.
    fn can_expand(&self, t: &Token) -> bool {
        let name = t.text.as_str();
        t.kind == TokenKind::Ident
            && (name == "_Pragma" || BUILT_IN.contains(&name) || self.macros.contains_key(name))
    }

    /// Runs the directives up to the next line of text, adds that line to `out` and
    /// returns where it starts there.
    fn next_line(&mut self) -> Option<usize> {
        loop {
            let source = self.sources.last_mut()?;
            let Some(first) = source.tokens.next() else {
                for cond in self.sources.pop()?.conds {
                    self.error(cond.span, "this `#if` has no `#endif`");
                }
                continue;
            };
            let start = self.out.len();
            let directive = first.is(Punct::Hash);
            let rest = std::iter::from_fn(|| source.tokens.next_if(|t| !t.line_start));
            self.out.extend(std::iter::once(first).chain(rest));
            if directive {
                let line = self.out.split_off(start);
                self.directive(&line);
            } else if !self.active() {
                self.out.truncate(start);
            } else {
                for t in &mut self.out[start..] {
                    t.row_major = self.row_major;
                    if t.is_word(VA_ARGS) {
                        self.diagnostics
                            .push(Diagnostic::error(t.span, VA_ARGS_ERROR));
                    }
                }
                return Some(start);
            }
        }
    }

    fn conds(&mut self) -> &mut Vec<Cond> {
        &mut self.sources.last_mut().expect("a file is open").conds
    }

    /// The line that is read now is not in a skipped block.
    fn active(&mut self) -> bool {
        self.conds().last().is_none_or(|c| c.active)
    }

    fn directive(&mut self, line: &[Token]) {
        let active = self.active();
        let Some(name_token) = line.get(1) else {
            if self.fxc && active {
                self.error(line[0].span, "a `#` without a directive");
            }
            return;
        };
        let span = line[0].span.to(line[line.len() - 1].span);
        let name = name_token.text.as_str();
        let rest = &line[2.min(line.len())..];
        // The tokens that FXC does not read. Only DXC ignores them.
        let extra = match name {
            "ifdef" | "ifndef" | "undef" => rest.get(1),
            "else" | "endif" => rest.first(),
            _ => None,
        };
        if let Some(t) = extra.filter(|_| self.fxc && active) {
            self.error(t.span, format!("unexpected token after `#{name}`"));
        }
        match name {
            "if" | "ifdef" | "ifndef" => {
                let keep = active && self.branch_condition(name, rest, span);
                self.conds().push(Cond {
                    active: keep,
                    taken: keep,
                    parent_active: active,
                    seen_else: false,
                    span,
                });
            }
            "elif" => match self.conds().last_mut() {
                Some(c) if !c.seen_else => {
                    let open = c.parent_active && !c.taken;
                    // FXC also reads the condition that ends the kept branch.
                    let read = open || active && self.fxc;
                    let keep = read && self.condition(rest, span) && open;
                    let c = self.conds().last_mut().expect("checked above");
                    c.active = keep;
                    c.taken |= keep;
                }
                Some(_) => self.error(span, format!("`#{name}` after `#else`")),
                None => self.error(span, format!("`#{name}` without `#if`")),
            },
            "else" => match self.conds().last_mut() {
                Some(c) if !c.seen_else => {
                    c.active = c.parent_active && !c.taken;
                    c.taken = true;
                    c.seen_else = true;
                }
                Some(_) => self.error(span, "a second `#else` in one `#if`"),
                None => self.error(span, "`#else` without `#if`"),
            },
            "endif" => {
                if self.conds().pop().is_none() {
                    self.error(span, "`#endif` without `#if`");
                }
            }
            _ if !active => {}
            "warning" if self.fxc => self.error(name_token.span, "FXC has no `#warning`"),
            "define" => self.define(rest, span),
            "undef" => match rest.first() {
                Some(t) if t.kind == TokenKind::Ident => {
                    self.forget_recursion(&t.text);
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
            "pragma" => self.pragma(rest, span),
            "line" => self.line(rest, span),
            // `# 5 "name"` is the line marker that preprocessors print.
            _ if name_token.kind == TokenKind::Int && !self.fxc => self.line(&line[1..], span),
            _ => self.error(name_token.span, format!("unknown directive `#{name}`")),
        }
    }

    fn pragma(&mut self, rest: &[Token], span: Span) {
        if rest.first().is_some_and(|t| t.is_word("once")) {
            if let Some(file) = self.files.get(span.file) {
                self.once.insert(file.name.clone());
            }
        } else if rest.first().is_some_and(|t| t.is_word("pack_matrix")) {
            let mut tokens = rest[1..].iter().cloned().map(PpToken::new).collect();
            if !self.fxc {
                tokens = self.expand(tokens, false);
            }
            let words: Vec<&str> = tokens.iter().map(|t| t.token.text.as_str()).collect();
            match words[..] {
                ["(", "row_major", ")"] => self.row_major = Some(true),
                ["(", "column_major", ")"] => self.row_major = Some(false),
                ["(", ")"] if self.fxc => self.row_major = None,
                // FXC and DXC ignore the whole pragma here.
                ["(", "row_major" | "column_major", ")", ..] => self.ignored_layout(span),
                _ if self.fxc => self.ignored_layout(span),
                _ => self.error(
                    span,
                    "`#pragma pack_matrix` needs `(row_major)` or `(column_major)`",
                ),
            }
        }
    }

    fn ignored_layout(&mut self, span: Span) {
        let message = "this `#pragma pack_matrix` changes nothing: only `(row_major)` and `(column_major)` do";
        self.diagnostics.push(Diagnostic::warning(span, message));
    }

    /// Runs `_Pragma ( "text" )`, whose name is `word`, if `input` goes on so.
    fn pragma_operator(&mut self, word: &PpToken, input: &mut VecDeque<PpToken>) -> bool {
        let is = |i: usize, kind| input.get(i).is_some_and(|t| t.token.kind == kind);
        if !is(0, TokenKind::Punct(Punct::LParen))
            || !is(1, TokenKind::Str)
            || !is(2, TokenKind::Punct(Punct::RParen))
        {
            return false;
        }
        let site = word.token.site();
        let string = &input[1].token.text;
        let text = unescape_name(&string[1..string.len() - 1]);
        input.drain(..3);
        let mut tokens = lex(site.file, &text, self.diagnostics);
        for t in &mut tokens {
            t.span = word.token.span;
            t.expanded_from = Some(site);
        }
        let before = self.row_major;
        self.pragma(&tokens, site);
        if self.row_major != before && self.spend(input.len(), site) {
            for t in input {
                t.token.row_major = self.row_major;
            }
        }
        true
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
        if BUILT_IN.contains(&name.text.as_str()) {
            let message = format!("the built-in macro `{}` is redefined", name.text);
            self.diagnostics.push(Diagnostic::warning(span, message));
        }
        self.forget_recursion(&name.text);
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
                    Some(t) if self.fxc && (t.is(Punct::RParen) || t.is(Punct::Ellipsis)) => {
                        self.error(t.span, "FXC needs a name for each macro parameter");
                        return;
                    }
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
                        // `args...` names the variadic parameter.
                        if !self.fxc
                            && rest.get(i + 1).is_some_and(|n| n.is(Punct::Ellipsis))
                            && rest.get(i + 2).is_some_and(|n| n.is(Punct::RParen))
                        {
                            variadic = true;
                            i += 3;
                            break;
                        }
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
        let is_paste = |t: Option<&Token>| t.is_some_and(|t| t.is(Punct::HashHash));
        if !self.fxc && (is_paste(body.first()) || is_paste(body.last())) {
            self.error(span, "`##` cannot be at the start or end of a macro");
            return;
        }
        let named = |p: &Vec<String>| p.iter().any(|p| p == VA_ARGS);
        if !params.as_ref().is_some_and(named) && body.iter().any(|t| t.is_word(VA_ARGS)) {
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
            && !self.fxc
            && body.iter().enumerate().any(|(i, t)| {
                t.is(Punct::Hash) && body_params.get(i + 1).copied().flatten().is_none()
            })
        {
            self.error(span, "`#` must be followed by a macro parameter");
            return;
        }
        if self.fxc {
            let names = body.iter().filter(|t| t.kind == TokenKind::Ident);
            self.in_bodies.extend(names.map(|t| t.text.clone()));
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
                let tokens = self.expand(tokens, false);
                expanded = tokens.into_iter().map(|t| t.token).collect();
                &expanded
            }
        };
        let (path, angled) = match rest.first() {
            Some(t) if t.kind == TokenKind::Str => (t.text[1..t.text.len() - 1].to_string(), false),
            Some(t) if t.text.starts_with('"') => {
                self.error(span, "the `#include` file name has no closing quote");
                return;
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
        if self.sources.len() > MAX_INCLUDE_DEPTH {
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
                self.open(file);
            }
            Err(message) => self.error(span, message),
        }
    }

    /// `#line number "name" flags`: the line after the directive gets `number`.
    fn line(&mut self, rest: &[Token], span: Span) {
        let mut tokens = rest.to_vec();
        if !self.fxc {
            let expanded = self.expand(tokens.into_iter().map(PpToken::new).collect(), false);
            tokens = expanded.into_iter().map(|t| t.token).collect();
        }
        let number = tokens
            .first()
            .filter(|t| t.kind == TokenKind::Int && t.text.bytes().all(|b| b.is_ascii_digit()))
            .and_then(|t| t.text.parse::<u32>().ok());
        let Some(number) = number else {
            self.error(span, "`#line` needs a line number from 0 to 4294967295");
            return;
        };
        let name = match &tokens[1..] {
            [] => None,
            [t, flags @ ..]
                if t.kind == TokenKind::Str
                    && (flags.is_empty() || !self.fxc)
                    && flags.iter().all(|f| f.kind == TokenKind::Int) =>
            {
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
            file.set_line(next, number as usize, name);
        }
    }

    /// The condition of an `#if`, `#ifdef` or `#ifndef` holds.
    fn branch_condition(&mut self, directive: &str, rest: &[Token], span: Span) -> bool {
        match directive {
            "if" => self.condition(rest, span),
            _ => self.defined_name(rest, span) == (directive == "ifdef"),
        }
    }

    /// The name after `#ifdef` or `#ifndef` is a macro.
    fn defined_name(&mut self, rest: &[Token], span: Span) -> bool {
        match rest.first() {
            Some(t) if t.kind == TokenKind::Ident => self.is_defined(&t.text, span),
            _ => {
                self.error(span, "this directive needs a macro name");
                false
            }
        }
    }

    /// For FXC, a macro that reaches itself and a built-in macro are not defined.
    fn is_defined(&mut self, name: &str, site: Span) -> bool {
        let defined = self.macros.contains_key(name);
        match self.fxc {
            true => defined && !self.reaches_itself(name, site),
            false => defined || BUILT_IN.contains(&name),
        }
    }

    /// Evaluates `__has_include ( name )` at the start of `rest`. Returns if the
    /// resolver finds the file and the number of tokens used.
    fn has_include(&mut self, rest: &[Token]) -> Option<(bool, usize)> {
        if !rest.get(1)?.is(Punct::LParen) {
            return None;
        }
        let (path, angled, close) = match rest.get(2)? {
            t if t.kind == TokenKind::Str => (t.text[1..t.text.len() - 1].to_string(), false, 3),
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

    /// The value of the built-in macro `token` at its place.
    fn built_in(&mut self, token: &Token) -> Token {
        // In a macro body, the line of the last token of the outermost call counts.
        let (file, at) = match token.expanded_from {
            Some(call) => (call.file, call.end.saturating_sub(1)),
            None => (token.span.file, token.span.start),
        };
        let file = self.files.get(file);
        let (kind, text) = match token.text.as_str() {
            "__LINE__" => {
                let line = file.map_or(0, |f| f.line(at));
                (TokenKind::Int, line.to_string())
            }
            "__COUNTER__" => {
                self.counter += 1;
                (TokenKind::Int, (self.counter - 1).to_string())
            }
            _ => {
                let mut text = String::from("\"");
                for c in file.map_or("", |f| f.name_at(at)).chars() {
                    if c == '"' || c == '\\' {
                        text.push('\\');
                    }
                    text.push(c);
                }
                text.push('"');
                (TokenKind::Str, text)
            }
        };
        Token {
            kind,
            text,
            ..token.clone()
        }
    }

    /// Evaluates the expression of an `#if` or `#elif`.
    fn condition(&mut self, rest: &[Token], span: Span) -> bool {
        let number = |value: bool, at: &Token| Token {
            kind: TokenKind::Int,
            text: u8::from(value).to_string(),
            ..at.clone()
        };
        let mut input = Vec::new();
        let mut i = 0;
        while i < rest.len() {
            let t = &rest[i];
            let mut used = 1;
            let mut token = t.clone();
            if t.is_word("__has_include") && !after_defined(&rest[..i]) {
                let Some((found, n)) = self.has_include(&rest[i..]) else {
                    self.error(
                        t.span,
                        "`__has_include` needs a file name in quotes or `<>`, in parentheses",
                    );
                    return false;
                };
                used = n;
                token = number(found, t);
            }
            input.push(PpToken::new(token));
            i += used;
        }
        self.in_condition = true;
        let expanded = self.expand(input, false);
        self.in_condition = false;
        let expanded: Vec<Token> = expanded.into_iter().map(|t| t.token).collect();
        let mut tokens = Vec::new();
        let mut i = 0;
        while let Some(t) = expanded.get(i) {
            if !t.is_word("defined") {
                tokens.push(t.clone());
                i += 1;
                continue;
            }
            let (name, used) = match &expanded[i + 1..] {
                [open, n, close, ..] if open.is(Punct::LParen) && close.is(Punct::RParen) => {
                    (Some(n), 4)
                }
                [n, ..] => (Some(n), 2),
                [] => (None, 1),
            };
            let Some(name) = name.filter(|n| n.kind == TokenKind::Ident) else {
                self.error(t.site(), "`defined` needs a macro name");
                return false;
            };
            tokens.push(number(self.is_defined(&name.text, t.site()), t));
            i += used;
        }
        if tokens.is_empty() {
            self.error(span, "`#if` needs an expression");
            return false;
        }
        let uncalled = |t: &&Token| {
            let mac = self.macros.get(&t.text);
            t.kind == TokenKind::Ident && mac.is_some_and(|m| m.params.is_some())
        };
        if let Some(t) = tokens.iter().find(uncalled).filter(|_| self.fxc) {
            self.error(
                t.site(),
                format!("the macro `{}` needs its arguments", t.text),
            );
            return false;
        }
        let mut eval = Eval::new(&tokens, self.fxc);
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

    /// The next token of the text is `(`, also on a later line, but not after a
    /// directive.
    fn at_paren(&mut self) -> bool {
        let mut files = self.sources.iter_mut().rev();
        let next = files.find_map(|s| s.tokens.peek());
        next.is_some_and(|t| t.is(Punct::LParen))
    }

    /// Reads the next line of text into an empty `input` if the text is `open`.
    /// Returns if `input` has a token.
    fn refill(&mut self, input: &mut VecDeque<PpToken>, open: bool) -> bool {
        if input.is_empty()
            && open
            && let Some(start) = self.next_line()
        {
            input.extend(self.out.drain(start..).map(PpToken::new));
        }
        !input.is_empty()
    }

    /// Expands the macros in `input`. With `open`, a macro call at the end of
    /// `input` goes on in the next lines of the file.
    fn expand(&mut self, input: Vec<PpToken>, open: bool) -> Vec<PpToken> {
        let mut input: VecDeque<PpToken> = input.into();
        let mut out = Vec::new();
        while let Some(t) = input.pop_front() {
            if self.over_budget {
                // The error is reported: the rest passes through unexpanded.
                out.push(t);
                out.extend(input);
                return out;
            }
            if t.token.kind != TokenKind::Ident {
                out.push(t);
                continue;
            }
            let name = &t.token.text;
            // In a macro argument, the name after `defined` expands too.
            if self.in_condition && self.expansion_depth == 0 && name == "defined" {
                out.push(t);
                if input.front().is_some_and(|n| n.token.is(Punct::LParen)) {
                    out.extend(input.pop_front());
                }
                out.extend(input.pop_front());
                continue;
            }
            if !self.fxc && name == "_Pragma" && self.pragma_operator(&t, &mut input) {
                continue;
            }
            let mac = match self.macros.get(name) {
                Some(mac) => Rc::clone(mac),
                None => {
                    if matches!(name.as_str(), "__LINE__" | "__FILE__")
                        || name == "__COUNTER__" && !self.fxc
                    {
                        out.push(PpToken {
                            token: self.built_in(&t.token),
                            hide: t.hide,
                        });
                    } else {
                        out.push(t);
                    }
                    continue;
                }
            };
            let id = self.ids[name];
            let mut site = t.token.site();
            if t.hide.binary_search(&id).is_ok() || self.fxc && self.reaches_itself(name, site) {
                out.push(t);
                continue;
            }
            if !self.spend(1 + mac.body.len(), site) {
                continue;
            }
            let (args, hide) = match mac.params {
                None => (Vec::new(), insert(&t.hide, id)),
                Some(params) => {
                    let called = match input.front() {
                        Some(n) => n.token.is(Punct::LParen),
                        None => open && self.at_paren(),
                    };
                    if !called {
                        out.push(t);
                        continue;
                    }
                    let limit = if mac.variadic { params } else { usize::MAX };
                    let Some((mut args, close)) = self.collect_args(&mut input, limit, open) else {
                        self.error(
                            site,
                            format!("the call of macro `{name}` has no closing `)`"),
                        );
                        continue;
                    };
                    if params == usize::from(mac.variadic) && args.len() == 1 && args[0].is_empty()
                    {
                        args.clear();
                    }
                    // The variadic argument may be absent.
                    let least = params - usize::from(mac.variadic);
                    if args.len() < least || args.len() > params {
                        let wanted = if mac.variadic {
                            format!("at least {least}")
                        } else {
                            least.to_string()
                        };
                        self.error(
                            site,
                            format!(
                                "macro `{name}` takes {wanted} argument(s), not {}",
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
            for mut token in body.into_iter().rev() {
                token.token.row_major = t.token.row_major;
                input.push_front(token);
            }
        }
        out
    }

    /// Drops the answers of `reaches_itself` that a new meaning of `name` can change.
    fn forget_recursion(&mut self, name: &str) {
        if self.in_bodies.contains(name) {
            self.recursive.clear();
        } else {
            self.recursive.remove(name);
        }
    }

    /// The words in the body of the macro `name`, also its parameters, can reach a macro
    /// that contains itself. FXC leaves such a macro as it is.
    fn reaches_itself(&mut self, name: &str, site: Span) -> bool {
        if let Some(&known) = self.recursive.get(name) {
            return known;
        }
        let mut open: HashSet<&str> = HashSet::from([name]);
        let mut done: HashSet<&str> = HashSet::new();
        let mut stack = vec![(name, 0)];
        let mut found = false;
        let mut steps = 0;
        while let Some((name, at)) = stack.pop() {
            let mac = &self.macros[name];
            let next = (at..mac.body.len()).find(|&i| {
                let t = &mac.body[i];
                t.kind == TokenKind::Ident
                    && self.recursive.get(&t.text) != Some(&false)
                    && !done.contains(t.text.as_str())
                    && self.macros.contains_key(&t.text)
            });
            steps += next.map_or(mac.body.len(), |i| i + 1) - at;
            let Some(i) = next else {
                open.remove(name);
                done.insert(name);
                continue;
            };
            let next = mac.body[i].text.as_str();
            stack.push((name, i + 1));
            if !open.insert(next) || self.recursive.contains_key(next) {
                found = true;
                break;
            }
            stack.push((next, 0));
        }
        let done: Vec<String> = done.into_iter().map(str::to_owned).collect();
        self.recursive.extend(done.into_iter().map(|n| (n, false)));
        self.recursive.insert(name.to_owned(), found);
        self.spend(steps, site);
        found
    }

    /// Takes `( args )` from the front of `input`. Returns the arguments and the `)`.
    /// The commas after the first `limit - 1` stay in the last argument.
    fn collect_args(
        &mut self,
        input: &mut VecDeque<PpToken>,
        limit: usize,
        open: bool,
    ) -> Option<(Vec<Vec<PpToken>>, PpToken)> {
        self.refill(input, open);
        input.pop_front();
        let mut args = vec![Vec::new()];
        let mut depth = 1;
        while self.refill(input, open) {
            let t = input.pop_front()?;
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

    /// The body of `mac` with its parameters replaced, `#` and `##` applied.
    fn substitute(
        &mut self,
        mac: &Macro,
        args: &[Vec<PpToken>],
        hide: &[u32],
        site: Span,
    ) -> Vec<PpToken> {
        let mut out = match self.fxc {
            true => self.fxc_body(mac, args, site),
            false => self.cpp_body(mac, args, site),
        };
        let entries = out.iter().map(|t| t.hide.len() + hide.len()).sum();
        if self.spend(entries, site) {
            for t in &mut out {
                t.hide = union(&t.hide, hide);
            }
        }
        out
    }

    /// The string of `arg`, for the `#` in a macro body.
    fn string(&mut self, arg: &[PpToken], hash: &Token, site: Span) -> Option<PpToken> {
        let string = stringify(arg, &from_body(hash, site));
        if !self.spend(string.text.len(), site) {
            return None;
        }
        let inside = &string.text[..string.text.len() - 1];
        let escapes = inside.len() - inside.trim_end_matches('\\').len();
        if escapes % 2 == 1 {
            self.error(site, "`#` makes a string that ends in a stray `\\`");
        }
        Some(PpToken::new(string))
    }

    /// FXC first puts every expanded argument in the body, and then joins the tokens around
    /// each `##`, also around one that an argument brought. An object-like macro keeps `##`.
    fn fxc_body(&mut self, mac: &Macro, args: &[Vec<PpToken>], site: Span) -> Vec<PpToken> {
        let from = |t| PpToken::new(from_body(t, site));
        if mac.params.is_none() {
            return mac.body.iter().map(from).collect();
        }
        let mut expanded: Vec<Option<Vec<PpToken>>> = vec![None; args.len()];
        for p in 0..args.len() {
            let is_empty = self.expanded_arg(args, p, &mut expanded, site).is_empty();
            if is_empty && !self.over_budget {
                self.error(site, "FXC needs a token in each macro argument");
                return Vec::new();
            }
        }
        let arg = |i: usize| expanded[mac.body_params[i]?].as_deref();
        let mut parts: Vec<PpToken> = Vec::new();
        let mut i = 0;
        while let Some(t) = mac.body.get(i) {
            if t.is(Punct::Hash) {
                if let Some(next) = mac.body.get(i + 1) {
                    let word = [from(next)];
                    parts.extend(self.string(arg(i + 1).unwrap_or(&word), t, site));
                }
                i += 2;
                continue;
            }
            match arg(i) {
                Some(arg) => {
                    if !self.spend(arg.len(), site) {
                        return parts;
                    }
                    let first = parts.len();
                    parts.extend(arg.iter().cloned());
                    parts[first].token.space_before = t.space_before;
                }
                None => parts.push(from(t)),
            }
            i += 1;
        }
        let mut out = Vec::new();
        let mut parts = parts.into_iter().peekable();
        while let Some(t) = parts.next() {
            if !t.token.is(Punct::HashHash) || out.is_empty() {
                out.push(t);
                continue;
            }
            while parts.next_if(|n| n.token.is(Punct::HashHash)).is_some() {}
            match parts.next() {
                Some(right) => self.paste(&mut out, vec![right], site),
                None => out.push(t),
            }
        }
        out
    }

    /// The body of `mac` with its parameters replaced, by the rules of C++.
    fn cpp_body(&mut self, mac: &Macro, args: &[Vec<PpToken>], site: Span) -> Vec<PpToken> {
        let param = |i: usize| mac.body_params.get(i).copied().flatten();
        let raw = |p: usize| args.get(p).map_or(&[][..], Vec::as_slice);
        let mut expanded: Vec<Option<Vec<PpToken>>> = vec![None; args.len()];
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
            if t.is(Punct::HashHash) {
                let Some(rhs) = body.get(i + 1) else { break };
                let rest = mac.variadic
                    && mac.params.is_some_and(|n| param(i + 1) == Some(n - 1))
                    && body[i - 1].is(Punct::Comma);
                let rhs: Vec<PpToken> = match param(i + 1) {
                    Some(p) if rest => self.expanded_arg(args, p, &mut expanded, site).to_vec(),
                    Some(p) => raw(p).to_vec(),
                    None => vec![PpToken::new(from_body(rhs, site))],
                };
                self.spend(rhs.len(), site);
                let empty_right = rhs.is_empty();
                if rest {
                    // `, ## __VA_ARGS__` pastes nothing: it drops the comma when the
                    // variadic argument is absent.
                    if args.len() < mac.params.unwrap_or(0) {
                        out.pop();
                    }
                    out.extend(rhs);
                } else if empty_left {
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
                out.extend(self.string(raw(p), t, site));
                i += 2;
                continue;
            }
            let pasted = body.get(i + 1).is_some_and(|n| n.is(Punct::HashHash));
            match param(i) {
                Some(p) => {
                    let arg = if pasted {
                        raw(p)
                    } else {
                        self.expanded_arg(args, p, &mut expanded, site)
                    };
                    if !self.spend(arg.len(), site) {
                        return out;
                    }
                    let first = out.len();
                    out.extend(arg.iter().cloned());
                    empty_left = pasted && arg.is_empty();
                    if let Some(first) = out.get_mut(first).filter(|_| !pasted) {
                        first.token.space_before = t.space_before;
                    }
                }
                None => out.push(PpToken::new(from_body(t, site))),
            }
            i += 1;
        }
        out
    }

    /// The argument `p` with its macros expanded, from `expanded` after the first use.
    fn expanded_arg<'e>(
        &mut self,
        args: &[Vec<PpToken>],
        p: usize,
        expanded: &'e mut [Option<Vec<PpToken>>],
        site: Span,
    ) -> &'e [PpToken] {
        let Some(arg) = args.get(p) else {
            return &[];
        };
        if expanded[p].is_none() && self.spend(arg.len(), site) {
            let mut arg = arg.clone();
            if self.expansion_depth < MAX_EXPANSION_DEPTH {
                self.expansion_depth += 1;
                arg = self.expand(arg, false);
                self.expansion_depth -= 1;
            } else {
                self.error(site, "macro arguments are nested too deep");
            }
            expanded[p] = Some(arg);
        }
        expanded[p].as_deref().unwrap_or(&[])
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
                if !self.fxc {
                    self.error(
                        site,
                        format!(
                            "pasting `{}` and `{}` does not make one token",
                            left.token.text, right.token.text
                        ),
                    );
                }
                out.push(left);
                out.push(right);
            }
        }
        out.extend(rhs);
    }
}

/// `tokens` ends in `defined` or `defined (`.
fn after_defined(tokens: &[Token]) -> bool {
    match tokens {
        [.., d, open] if open.is(Punct::LParen) => d.is_word("defined"),
        [.., d] => d.is_word("defined"),
        [] => false,
    }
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

/// The binary operators that FXC does not have in `#if`.
const CPP_ONLY: [Punct; 3] = [Punct::Shl, Punct::Shr, Punct::Percent];

/// The deepest nesting of an `#if` expression.
const MAX_IF_DEPTH: usize = 64;

/// A value in `#if`: 64 bits, signed or unsigned as in C. FXC has 32 unsigned bits.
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
    fxc: bool,
    pos: usize,
    error: Option<(Span, String)>,
    depth: usize,
    /// Above 0 inside an operand that is not evaluated, such as the right side of
    /// `0 && x`. There a division by zero is not an error.
    skip: usize,
}

impl Eval<'_> {
    fn new(tokens: &[Token], fxc: bool) -> Eval<'_> {
        Eval {
            tokens,
            fxc,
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
            let Some(level) = binary_level(op).filter(|_| !self.fxc || !CPP_ONLY.contains(&op))
            else {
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
                Some(value) => self.wrap(value),
                None => return self.fail("division by zero in `#if`"),
            };
        }
    }

    /// The value in the integer type of the dialect.
    fn wrap(&self, value: Value) -> Value {
        if self.fxc {
            Value {
                bits: value.bits & u64::from(u32::MAX),
                unsigned: true,
            }
        } else {
            value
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
        let value = self.nested(Self::unary_inner);
        self.wrap(value)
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
            TokenKind::Punct(Punct::Tilde) if !self.fxc => {
                let v = self.unary();
                Value { bits: !v.bits, ..v }
            }
            TokenKind::Punct(Punct::LParen) => {
                // As in C++, a comma is an operator inside parentheses only.
                let mut v = self.ternary();
                while !self.fxc && self.eat(Punct::Comma) {
                    v = self.ternary();
                }
                if self.eat(Punct::RParen) {
                    v
                } else {
                    self.fail("expected `)` in `#if`")
                }
            }
            TokenKind::Int => match parse_int(&t.text).filter(|_| is_valid_number(&t.text)) {
                Some((bits, _)) if self.fxc && bits > u64::from(u32::MAX) => {
                    self.pos -= 1;
                    self.fail("an integer in `#if` has more than 32 bits")
                }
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
            TokenKind::Ident => Value::truth(!self.fxc && t.text == "true"),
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
pub(crate) fn char_value(text: &str) -> Option<u32> {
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

/// Parses a decimal, hex, binary or octal integer with an optional `u` or `l` suffix.
/// Returns its bits and if it is unsigned: a `u` suffix, or too large for `i64`.
pub(crate) fn parse_int(text: &str) -> Option<(u64, bool)> {
    let digits = text.trim_end_matches(['u', 'U', 'l', 'L']);
    let suffix = &text[digits.len()..];
    let value = if let Some(hex) = digits
        .strip_prefix("0x")
        .or_else(|| digits.strip_prefix("0X"))
    {
        u64::from_str_radix(hex, 16).ok()?
    } else if let Some(binary) = digits
        .strip_prefix("0b")
        .or_else(|| digits.strip_prefix("0B"))
    {
        u64::from_str_radix(binary, 2).ok()?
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

    fn run_fxc_with(text: &str) -> (String, Vec<Diagnostic>) {
        let mut files = SourceFiles::default();
        let main = files.add("main", text);
        let mut d = Vec::new();
        let tokens = preprocess_files(&mut files, &[main], &[], true, &mut NoIncludes, &mut d);
        let text: Vec<&str> = tokens.iter().map(|t| t.text.as_str()).collect();
        (text.join(" "), d)
    }

    fn run_fxc(text: &str) -> String {
        let (out, d) = run_fxc_with(text);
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
            "#line 4294967296",
            "#line 0x10",
            "#line 1 x",
            "#line 1 \"a\" b",
        ] {
            assert_eq!(errors(text).len(), 1, "{text}");
        }
        assert_eq!(run("#line 0\n__LINE__\n__LINE__"), "0 1");
        assert_eq!(
            run("#line 4294967295 \"a\" 3 4\n__LINE__ __FILE__"),
            "4294967295 \"a\""
        );
        assert_eq!(run("# 5 \"b\" 1\n__LINE__ __FILE__"), "5 \"b\"");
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
                "#define F(x){}\nF({})",
                " x".repeat(200_000),
                "y ".repeat(200_000)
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
                ("open.h", false) => Ok((path.into(), "1 +\n".into())),
                ("column.h", false) => {
                    Ok((path.into(), "#pragma pack_matrix(column_major)\n".into()))
                }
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
        // The line of the last token of the outermost call, but an argument on its
        // own line keeps it. FXC, D3DX9 and DXC agree.
        assert_eq!(run("#define F(x) __LINE__ x\n\nF(\n1)"), "4 1");
        let nested =
            "#define L __LINE__\n#define F(x) x __LINE__\n#define G(x) F(x)\nG(\n1\n) F(\nL\n)";
        assert_eq!(run(nested), "1 6 7 8");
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
    fn a_redefined_built_in_macro_is_a_warning() {
        let (out, d) = run_with("#define __LINE__ 7\n__LINE__", &mut NoIncludes);
        assert_eq!(out, "7");
        assert_eq!(d.len(), 1, "{d:?}");
        assert_eq!(d[0].severity, crate::Severity::Warning);
    }

    #[test]
    fn counter_counts_up_and_an_argument_expands_once() {
        assert_eq!(
            run("#define F(x) x x\n__COUNTER__ F(__COUNTER__) __COUNTER__"),
            "0 1 1 2"
        );
    }

    #[test]
    fn defined_can_come_from_a_macro() {
        let text = "#define A 1\n#define B B\n#define USE defined(A) && !defined C\n#define IS(x) (defined(x) && defined x)\n#if USE\nyes\n#endif\n#if !IS(C)\nyes\n#endif";
        assert_eq!(run(text), "yes yes");
        assert_eq!(run_fxc(text), "yes yes");
        // The argument expands before it is a name.
        for call in ["IS(A)", "ID(defined(A))"] {
            let text = format!(
                "#define A 1\n#define IS(x) defined(x)\n#define ID(x) x\n#if {call}\n#endif"
            );
            assert_eq!(errors(&text), ["`defined` needs a macro name"]);
        }
        assert_eq!(errors("#if defined\n#endif").len(), 1);
        assert_eq!(errors("#define A 1\n#if defined(1)\n#endif").len(), 1);
    }

    #[test]
    fn directives_between_the_arguments_of_a_call_run() {
        let text = "#define M(x) x\n#define FOO\nM(1 +\n#ifdef FOO\n10\n#else\n20\n#endif\n#define N 3\n+ N\n#undef M\n) M(2)";
        assert_eq!(run(text), "1 + 10 + 3 M ( 2 )");
        let (out, d) = run_with("#define M(x) x\nM(\n#include \"open.h\"\n2) 3", &mut Files);
        assert!(d.is_empty(), "{d:?}");
        assert_eq!(out, "1 + 2 3");
        assert_eq!(errors("#define M(x) x\nM(1\n#if 1\n2").len(), 2);
    }

    #[test]
    fn a_comma_before_pasted_variadic_arguments_goes_with_them() {
        let text = "#define F(a, ...) f(a, ## __VA_ARGS__)\n#define N 4\nF(1, 2, N) F(1) F(1, )";
        assert_eq!(run(text), "f ( 1 , 2 , 4 ) f ( 1 ) f ( 1 , )");
        let text = "#define F(args...) f(0, ##args)\nF(1, 2) F()";
        assert_eq!(run(text), "f ( 0 , 1 , 2 ) f ( 0 )");
        assert_eq!(errors("#define F(args...) __VA_ARGS__").len(), 1);
    }

    #[test]
    fn a_part_of_a_number_can_be_pasted() {
        let text = "#define CAT(a, b) a##b\n#define C3(a, b, c) a##b##c\nCAT(0x, F) CAT(4, c) CAT(B, 16_t) C3(0x, 1, F) CAT(1, .5)";
        assert_eq!(run(text), "0xF 4c B16_t 0x1F 1.5");
    }

    #[test]
    fn a_string_without_a_closing_quote_may_be_in_a_skipped_block() {
        assert_eq!(
            run("#if 0\n\"open\ndon't\n#endif\n#define A \"open\nok"),
            "ok"
        );
        assert_eq!(errors("#error it's \"wrong"), ["#error it's \"wrong"]);
    }

    #[test]
    fn true_in_if_is_one_in_cpp_and_zero_in_fxc() {
        let text = "#define FOG true\n#if FOG && !false\n1\n#else\n0\n#endif";
        assert_eq!(run(text), "1");
        assert_eq!(run_fxc(text), "0");
    }

    #[test]
    fn fxc_has_32_unsigned_bits_in_if() {
        let text =
            "#if -1 < 0\nsigned\n#endif\n#if 0xFFFFFFFF == -1 && -7 / 2 != -3\nunsigned\n#endif";
        assert_eq!(run(text), "signed");
        assert_eq!(run_fxc(text), "unsigned");
        assert_eq!(run("#if 0x1FFFFFFFF\nyes\n#endif"), "yes");
    }

    #[test]
    fn fxc_leaves_a_macro_that_reaches_itself() {
        let text = "#define N 5\n#define lerp(a, b, t) lerp(a, b, saturate(t))\nlerp(1, 2, N)";
        assert_eq!(run(text), "lerp ( 1 , 2 , saturate ( 5 ) )");
        assert_eq!(run_fxc(text), "lerp ( 1 , 2 , 5 )");
        assert_eq!(
            run_fxc("#define a b + 1\n#define b a\n#define c b\na b c"),
            "a b c"
        );
        let text = "#define x x + 1\n#define F(y) y * 2\n#define GET(t) t.x\nF(x) GET(v)";
        assert_eq!(run_fxc(text), "x * 2 GET ( v )");
        // The answer changes with the macros.
        assert_eq!(
            run_fxc("#define a b\na\n#define b a\na\n#undef b\na"),
            "b a b"
        );
    }

    #[test]
    fn fxc_expands_arguments_before_paste_and_stringify() {
        let text = "#define SUF 1\n#define CAT(a, b) a##b\n#define S(x) #x\nCAT(x, SUF) CAT(SUF, SUF) S(SUF)";
        assert_eq!(run(text), "xSUF SUFSUF \"SUF\"");
        assert_eq!(run_fxc(text), "x1 11 \"1\"");
        assert_eq!(run_fxc("#define FIELD(n) v.##n\nFIELD(y)"), "v . y");
    }

    #[test]
    fn fxc_puts_the_arguments_in_the_body_before_it_joins_tokens() {
        let text = "#define P a##b\n#define F(x) [x]\n#define G(x) x##c\n#define S(x) c###x\n";
        assert_eq!(
            run_fxc(&format!("{text}F(P) G(P) F(a ## b) G(a ##) S(1) P")),
            "[ ab ] abc [ ab ] ac c \"1\" a ## b"
        );
        // A `##` without two sides stays, and `#` takes any token.
        let text = "#define E(x) x##\n#define H(x) #b #x #\n#define N ##\n";
        assert_eq!(run_fxc(&format!("{text}E(1) H(2)")), "1 ## \"b\" \"2\"");
        assert_eq!(errors(text).len(), 3);
    }

    #[test]
    fn fxc_does_not_define_a_macro_that_reaches_itself() {
        let test = |name: &str| format!("#ifdef {name}\nyes\n#else\nno\n#endif\n");
        for (macros, name, defined) in [
            ("#define F F\n", "F", "no"),
            ("#define F(p) F(p)\n", "F", "no"),
            ("#define F G\n#define G F\n", "G", "no"),
            ("#define G F\n#define F F\n", "G", "no"),
            // The name of a parameter counts as well.
            ("#define F(F) F\n", "F", "no"),
            ("#define F(x) x\n#define x 1\n", "F", "yes"),
            ("#define F F\n#undef F\n#define F 1\n", "F", "yes"),
            ("", "__LINE__", "no"),
        ] {
            assert_eq!(run_fxc(&format!("{macros}{}", test(name))), defined);
            let with_if = format!("{macros}#if defined({name})\nyes\n#else\nno\n#endif");
            assert_eq!(run_fxc(&with_if), defined);
            assert_eq!(run(&format!("{macros}{}", test(name))), "yes");
        }
        assert_eq!(run_fxc("__COUNTER__"), "__COUNTER__");
    }

    #[test]
    fn fxc_rejects_forms_that_only_dxc_takes() {
        let macros = "#define F(a) a\n#define E\n#define N(x)\n";
        for text in [
            "F()",
            "F( /* */ )",
            "F(E)",
            "F(N(1))",
            "#define G() 1",
            "#define G(...) 1",
            "#define G(a...) 1",
            "#if F == 0\n#endif",
            "#if 1 << 2\n#endif",
            "#if 4 >> 2\n#endif",
            "#if 5 % 2\n#endif",
            "#if ~0\n#endif",
            "#if (0, 1)\n#endif",
            "#if 0 && (1 << 2)\n#endif",
            "#if 1\n#elif 1 << 2\n#endif",
            "#",
            "#warning x",
            "# 5 \"a.h\"",
            "#line 5 \"a.h\" 1",
            "#define L 5\n#line L",
            "#undef F G",
            "#ifdef F G\n#endif",
            "#ifndef F G\n#endif",
            "#if 1\n#else x\n#endif",
            "#if 1\n#endif x",
        ] {
            let text = format!("{macros}{text}");
            assert_eq!(run_fxc_with(&text).1.len(), 1, "{text}");
            let (_, d) = run_with(&text, &mut NoIncludes);
            assert!(
                d.iter().all(|d| d.severity != crate::Severity::Error),
                "{text}"
            );
        }
        for text in [
            "F(E 1)",
            "#if 0\n#\n#define G() 1\n#warning x\n#ifdef F G\n#endif x\nF()\n#endif x",
            "#if 0\n#else x\n#endif",
            "#if 1\n#elif 1\n#elif 1 << 2\n#endif",
        ] {
            run_fxc(&format!("{macros}{text}"));
        }
    }

    #[test]
    fn a_macro_that_does_not_change_is_checked_once() {
        let list: String = (0..500).map(|i| format!("+B{i}")).collect();
        let parts: String = (0..500).map(|i| format!("#define B{i} {i}\n")).collect();
        let uses = |i: usize| format!("#define Q{i}\n#ifdef BIG\n#endif\n#undef Q{i}\n");
        let uses: String = (0..20_000).map(uses).collect();
        assert_eq!(run_fxc(&format!("#define BIG 0{list}\n{parts}{uses}")), "");
    }

    #[test]
    fn a_long_chain_of_macros_uses_no_stack_in_fxc() {
        let chain: String = (1..=20_000)
            .map(|i| format!("#define M{i} M{}\n", i - 1))
            .collect();
        assert_eq!(run_fxc(&format!("#define M0 x\n{chain}M2000")), "x");
    }

    #[test]
    fn pack_matrix_marks_the_tokens_after_it() {
        let text =
            "a\n#pragma pack_matrix(row_major)\n#define M b c\nM\n#include \"column.h\"\nM d";
        let mut files = SourceFiles::default();
        let main = files.add("main", text);
        let mut d = Vec::new();
        let tokens = preprocess(&mut files, main, &[], &mut Files, &mut d);
        assert!(d.is_empty(), "{d:?}");
        let marks: Vec<_> = tokens.iter().map(|t| t.row_major).collect();
        let (row, column) = (Some(true), Some(false));
        assert_eq!(marks, [None, row, row, column, column, column]);
        for text in ["", "()", " row_major", "(row_major) x", "(ROW_MAJOR)"] {
            let text = format!("#pragma pack_matrix{text}");
            let (_, d) = run_with(&text, &mut NoIncludes);
            assert_eq!(d.len(), 1, "{text}");
            let is_warning = d[0].severity == crate::Severity::Warning;
            assert_eq!(is_warning, text.ends_with(") x"), "{text}");
            let (_, d) = run_fxc_with(&text);
            assert!(d.iter().all(|d| d.severity == crate::Severity::Warning));
        }
        let marks = |fxc: bool, text: &str| {
            let mut files = SourceFiles::default();
            let main = files.add("main", text);
            let mut d = Vec::new();
            let sources = &[main];
            let tokens = preprocess_files(&mut files, sources, &[], fxc, &mut NoIncludes, &mut d);
            tokens.iter().map(|t| t.row_major).collect::<Vec<_>>()
        };
        let text = "#pragma pack_matrix(row_major)\na\n#pragma pack_matrix()\nb";
        assert_eq!(marks(true, text), [row, None]);
        let text = "#define ROW row_major\n#pragma pack_matrix(ROW)\na";
        assert_eq!(
            (marks(true, text), marks(false, text)),
            (vec![None], vec![row])
        );
    }

    #[test]
    fn the_pragma_operator_runs_a_pragma() {
        let text = "#define P(x) _Pragma(#x)\na P(pack_matrix(row_major)) b\n_Pragma(\"foo\") c";
        let mut files = SourceFiles::default();
        let main = files.add("main", text);
        let mut d = Vec::new();
        let tokens = preprocess(&mut files, main, &[], &mut NoIncludes, &mut d);
        assert!(d.is_empty(), "{d:?}");
        let marks: Vec<_> = tokens.iter().map(|t| (&*t.text, t.row_major)).collect();
        assert_eq!(marks, [("a", None), ("b", Some(true)), ("c", Some(true))]);
    }

    #[test]
    fn a_directive_between_a_macro_name_and_its_parenthesis_ends_the_call() {
        assert_eq!(run("#define F(x) x\nF\n(1) F\n#define N\n(2)"), "1 F ( 2 )");
    }

    #[test]
    fn dxc_macros_are_defined_without_fxc() {
        let text = "__HLSL_VERSION __hlsl_dx_compiler";
        assert_eq!(run(text), "2021 1");
        assert_eq!(run_fxc(text), text);
        let mut files = SourceFiles::default();
        let main = files.add("main", text);
        let mut d = Vec::new();
        let defines = [("__HLSL_VERSION".to_string(), "2018".to_string())];
        let tokens = preprocess(&mut files, main, &defines, &mut NoIncludes, &mut d);
        assert!(d.is_empty(), "{d:?}");
        assert_eq!(tokens[0].text, "2018");
    }

    #[test]
    fn elifdef_is_no_directive_as_in_fxc_and_dxc() {
        let text = "#define B\n#if 0\na\n#elifdef B\nb\n#else\nc\n#endif";
        assert_eq!(run(text), "c");
        assert_eq!(errors("#if 1\n#elifndef A\n#endif").len(), 1);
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
