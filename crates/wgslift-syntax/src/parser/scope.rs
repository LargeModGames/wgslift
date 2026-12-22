//! The scopes of names, so that the parser can tell a type from a value.

use super::*;

/// The most bases and used namespaces that the search for one name visits.
const MAX_ALSO: usize = 64;

/// What the declarations of a name in one scope make of it.
#[derive(Clone, Copy, Default)]
pub(super) struct Symbol {
    pub is_type: bool,
    /// A variable or a function, which hides a type of the same scope.
    pub is_value: bool,
    pub is_template: bool,
    /// A typedef of a matrix without a layout.
    pub is_matrix: bool,
    /// The scope of the members of a namespace or a struct.
    pub members: Option<usize>,
}

/// The names of the file, a namespace, a struct, a function or a statement.
#[derive(Default)]
pub(super) struct Scope {
    names: HashMap<String, Symbol>,
    /// The scopes of the bases, and of the namespaces after `using namespace`.
    also: Vec<usize>,
    /// It has the parameters of a template, whose own name belongs to the scope around.
    of_template: bool,
}

impl Parser<'_> {
    /// Opens a scope that ends with `close_scope`.
    pub(super) fn open_scope(&mut self) {
        self.open.push(self.scopes.len());
        self.scopes.push(Scope::default());
    }

    pub(super) fn close_scope(&mut self) {
        let scope = self.open.pop().expect("a scope is open");
        self.scopes.truncate(scope);
    }

    /// Declares a parameter of the template whose scope is the innermost one.
    pub(super) fn declare_template_param(&mut self, name: &str, is_type: bool) {
        let scope = *self.open.last().expect("a scope is open");
        let scope = &mut self.scopes[scope];
        scope.of_template = true;
        let symbol = scope.names.entry(name.to_string()).or_default();
        symbol.is_type |= is_type;
        symbol.is_value |= !is_type;
    }

    /// The entry of `name` in the innermost scope.
    pub(super) fn symbol(&mut self, name: &str) -> &mut Symbol {
        let is_own = |&&s: &&usize| !self.scopes[s].of_template;
        let scope = *self
            .open
            .iter()
            .rev()
            .find(is_own)
            .expect("a scope is open");
        self.scopes[scope]
            .names
            .entry(name.to_string())
            .or_default()
    }

    pub(super) fn declare_type(&mut self, name: &str) {
        self.symbol(name).is_type = true;
    }

    /// Declares a variable or a function.
    pub(super) fn declare_value(&mut self, name: &str) {
        self.symbol(name).is_value = true;
    }

    /// The scope of the members of the namespace or struct `name`, which is declared in
    /// the innermost scope.
    pub(super) fn members_of(&mut self, name: &str) -> usize {
        let next = self.scopes.len();
        let members = *self.symbol(name).members.get_or_insert(next);
        if members == next {
            self.scopes.push(Scope::default());
        }
        members
    }

    /// The names of the struct or namespace `name` are also names of `scope`.
    pub(super) fn include_scope(&mut self, scope: usize, name: &str) {
        let also = &self.scopes[scope].also;
        if let Some(members) = self.find(name).and_then(|s| s.members)
            && !also.contains(&members)
        {
            self.scopes[scope].also.push(members);
        }
    }

    /// Opens the scopes of the namespaces and structs before the last `::` in `name`.
    pub(super) fn enter_outer(&mut self, name: &str) {
        let Some((outer, _)) = name.rsplit_once("::") else {
            return;
        };
        let mut parts = outer.split("::");
        let mut next = parts.next().and_then(|first| self.outer(first));
        while let Some(scope) = next {
            self.open.push(scope);
            next = parts.next().and_then(|p| self.member(scope, p)?.members);
        }
    }

    /// The scope of the namespace or struct `name`.
    fn outer(&self, name: &str) -> Option<usize> {
        let mut scopes = self.open.iter().rev();
        scopes.find_map(|&s| self.member(s, name)?.members)
    }

    /// The declaration that `name`, for example `x`, `N::x` or `::x`, refers to here.
    pub(super) fn find(&self, name: &str) -> Option<Symbol> {
        let Some((first, rest)) = name.split_once("::") else {
            return self.open.iter().rev().find_map(|&s| self.member(s, name));
        };
        let mut scope = if first.is_empty() {
            0
        } else {
            self.outer(first)?
        };
        let mut rest = rest;
        while let Some((part, after)) = rest.split_once("::") {
            scope = self.member(scope, part)?.members?;
            rest = after;
        }
        self.member(scope, rest)
    }

    /// The entry of `name` in `scope`, or in the scopes that belong to it.
    fn member(&self, scope: usize, name: &str) -> Option<Symbol> {
        let own = &self.scopes[scope];
        if let Some(found) = own.names.get(name) {
            return Some(*found);
        }
        let mut also: Vec<usize> = own.also.iter().copied().take(MAX_ALSO).collect();
        let mut next = 0;
        while let Some(&scope) = also.get(next) {
            let scope = &self.scopes[scope];
            if let Some(found) = scope.names.get(name) {
                return Some(*found);
            }
            let room = MAX_ALSO - also.len();
            also.extend(scope.also.iter().take(room));
            next += 1;
        }
        None
    }

    /// `name` is a type where the parser is.
    pub(super) fn is_type_name(&self, name: &str) -> bool {
        match self.find(name) {
            Some(symbol) => symbol.is_type && !symbol.is_value,
            None => is_builtin_type(name.trim_start_matches("::")),
        }
    }

    /// `name` is a type or a function that takes arguments in `<>`.
    pub(super) fn is_template(&self, name: &str) -> bool {
        match self.find(name) {
            Some(symbol) => symbol.is_template,
            None => is_template_type(name.trim_start_matches("::")),
        }
    }
}
