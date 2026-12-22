//! Declarations: types, templates, functions, variables and buffers.

use super::*;

/// The operators that a struct can overload, apart from `()` and `[]`.
const OVERLOADS: [Punct; 19] = [
    Punct::Plus,
    Punct::Minus,
    Punct::Star,
    Punct::Slash,
    Punct::Percent,
    Punct::Lt,
    Punct::Gt,
    Punct::LtEq,
    Punct::GtEq,
    Punct::EqEq,
    Punct::NotEq,
    Punct::AndAnd,
    Punct::OrOr,
    Punct::Bang,
    Punct::Tilde,
    Punct::Amp,
    Punct::Pipe,
    Punct::Caret,
    Punct::Comma,
];

/// `args` are the names of `params`, as in `template<typename T> void S<T>::f() {}`.
fn are_params(args: &[TypeArg], params: &[TemplateParam]) -> bool {
    let same = |(arg, param): (&TypeArg, &TemplateParam)| {
        let name = match arg {
            TypeArg::Type(t) => &t.name.name,
            TypeArg::Expr(Expr {
                kind: ExprKind::Ident(name),
                ..
            }) => name,
            _ => return false,
        };
        param.name.as_ref().is_some_and(|p| p.name == *name)
    };
    args.len() == params.len() && args.iter().zip(params).all(same)
}

impl Parser<'_> {
    /// One entry of a file, a namespace, a struct or a buffer. The types that a
    /// declaration defines come before its functions and variables.
    pub(super) fn item(&mut self, items: &mut Vec<Item>) -> PResult<()> {
        if self.eat(Punct::Semi) {
            return Ok(());
        }
        let start = self.here();
        let attributes = self.attributes()?;
        if self.at_word("namespace") {
            self.no_attributes(&attributes)?;
            return self.namespace(items);
        }
        if self.at_word("typedef") {
            return self.typedef(items);
        }
        if self.at_word("using") {
            return self.using(Vec::new(), items);
        }
        if self.at_word("template") {
            self.no_attributes(&attributes)?;
            return self.template(items);
        }
        if self.at_word("cbuffer") || self.at_word("tbuffer") {
            return self.buffer(start, attributes, items);
        }
        if self.at_technique() {
            self.no_attributes(&attributes)?;
            return self.technique(items);
        }
        if self.at_word("_Static_assert") {
            return self.static_assert(items);
        }
        if self.in_struct && self.at(Punct::Tilde) {
            return Err(self.error(start, "destructors are not supported"));
        }
        self.declaration(start, attributes, None, items)
    }

    fn static_assert(&mut self, items: &mut Vec<Item>) -> PResult<()> {
        let start = self.here();
        self.pos += 1;
        let args = self.call_args()?;
        self.expect(Punct::Semi)?;
        let span = self.since(start);
        let mut args = args.into_iter();
        let (Some(cond), message, None) = (args.next(), args.next(), args.next()) else {
            return Err(self.error(span, "`_Static_assert` takes a condition and a message"));
        };
        items.push(Item::StaticAssert(StaticAssert {
            cond,
            message,
            span,
        }));
        Ok(())
    }

    fn no_attributes(&mut self, attributes: &[Attribute]) -> PResult<()> {
        match attributes.first() {
            Some(a) => Err(self.error(a.span, "attributes are not allowed here")),
            None => Ok(()),
        }
    }

    /// `namespace [Name] { items }`, or `namespace A::B { items }`.
    fn namespace(&mut self, items: &mut Vec<Item>) -> PResult<()> {
        let start = self.here();
        self.pos += 1;
        let mut names = Vec::new();
        if !self.at(Punct::LBrace) {
            names.push(self.ident()?);
            while self.eat(Punct::ColonColon) {
                names.push(self.ident()?);
            }
        }
        self.expect(Punct::LBrace)?;
        let outer = self.path.len();
        for name in &names {
            let id = self.outer_id(&name.name);
            self.path.push(id);
        }
        let mut inner = Vec::new();
        let parsed = self.nested(|p| p.body_list(|p| p.item(&mut inner)));
        self.path.truncate(outer);
        parsed?;
        let span = self.since(start);
        let mut namespace = Namespace {
            name: names.pop(),
            items: inner,
            span,
        };
        while let Some(name) = names.pop() {
            namespace = Namespace {
                name: Some(name),
                items: vec![Item::Namespace(namespace)],
                span,
            };
        }
        items.push(Item::Namespace(namespace));
        Ok(())
    }

    /// Functions and variables, with the type that they define. `S::f` defines a
    /// method outside of its struct. `template` has the parameters after `template`.
    pub(super) fn declaration(
        &mut self,
        start: Span,
        attributes: Vec<Attribute>,
        template: Option<Vec<TemplateParam>>,
        items: &mut Vec<Item>,
    ) -> PResult<()> {
        let modifiers = self.modifiers();
        if self.at_word("operator") {
            let template = template.unwrap_or_default();
            return self.conversion(start, attributes, modifiers, template, items);
        }
        let first = items.len();
        let ty = self.declared_type(items)?;
        let variable = VarDecl {
            attributes,
            modifiers,
            ty,
            declarators: Vec::new(),
            span: start,
        };
        let defines_type = items.len() > first;
        self.declared(variable, template, defines_type, items)
    }

    /// The names of a declaration, after its type.
    // Not inlined: its large frame would count for each level of nested structs.
    #[inline(never)]
    fn declared(
        &mut self,
        mut decl: VarDecl,
        template: Option<Vec<TemplateParam>>,
        defines_type: bool,
        items: &mut Vec<Item>,
    ) -> PResult<()> {
        let unnamed = decl.ty.name.name.starts_with('<');
        if !defines_type {
            self.modifiers_after_type(&mut decl.modifiers);
        }
        if self.eat(Punct::Semi) {
            if defines_type {
                self.no_attributes(&decl.attributes)?;
            }
            if unnamed {
                let message = "a struct without a name needs a variable";
                return Err(self.error(decl.ty.span, message));
            }
            return Ok(());
        }
        self.add_layout(&mut decl.modifiers, &decl.ty);
        let before = decl.attributes.len();
        loop {
            let (name, specialization) = if self.at_bits() {
                (self.unnamed("field", self.here()), None)
            } else {
                self.declared_name(template.as_deref())?
            };
            if self.at(Punct::LParen) {
                if defines_type && !unnamed {
                    let message = "a type cannot be defined as the result of a function";
                    return Err(self.error(decl.ty.span, message));
                }
                let function = self.function(Function {
                    template: template.clone().unwrap_or_default(),
                    specialization,
                    attributes: decl.attributes.clone(),
                    modifiers: decl.modifiers.clone(),
                    return_type: decl.ty.clone(),
                    name,
                    params: Vec::new(),
                    return_bindings: Bindings::default(),
                    body: None,
                    span: decl.span,
                })?;
                let ends = function.body.is_some();
                items.push(Item::Function(function));
                if ends {
                    break;
                }
            } else if template.is_some() {
                return Err(self.error(name.span, "variable templates are not supported"));
            } else {
                let variable = self.declarator(name, &mut decl.attributes)?;
                self.declare(&variable.name.name);
                decl.declarators.push(variable);
            }
            if !self.eat(Punct::Comma) {
                self.expect(Punct::Semi)?;
                break;
            }
        }
        if let (Some(a), [_, _, ..]) = (decl.attributes.get(before), &decl.declarators[..]) {
            let message = "a variable with an attribute after its name needs its own declaration";
            return Err(self.error(a.span, message));
        }
        if !decl.declarators.is_empty() {
            decl.span = self.since(decl.span);
            items.push(Item::Variable(decl));
        }
        Ok(())
    }

    /// Adds the layout of `#pragma pack_matrix` to a matrix without one. The first name
    /// comes next.
    fn add_layout(&self, modifiers: &mut Vec<Modifier>, ty: &TypeRef) {
        if let Some(row_major) = self.peek().and_then(|t| t.row_major)
            && self.has_no_layout(modifiers, ty)
        {
            modifiers.push(if row_major {
                Modifier::RowMajor
            } else {
                Modifier::ColumnMajor
            });
        }
    }

    /// The type is a matrix, and nothing says how it is stored.
    fn has_no_layout(&self, modifiers: &[Modifier], ty: &TypeRef) -> bool {
        let name = ty.name.name.trim_start_matches("::");
        let is_matrix = self.is_declared(&self.matrix_types, name)
            || is_builtin_type(name)
                && (name == "matrix" || name.as_bytes().iter().rev().nth(1) == Some(&b'x'));
        is_matrix
            && !modifiers
                .iter()
                .any(|m| matches!(m, Modifier::RowMajor | Modifier::ColumnMajor))
    }

    /// `operator float() { ... }`, which converts an object of its struct.
    fn conversion(
        &mut self,
        start: Span,
        attributes: Vec<Attribute>,
        modifiers: Vec<Modifier>,
        template: Vec<TemplateParam>,
        items: &mut Vec<Item>,
    ) -> PResult<()> {
        let word = self.here();
        self.pos += 1;
        let return_type = self.type_ref()?;
        let function = self.function(Function {
            template,
            specialization: None,
            attributes,
            modifiers,
            name: Ident {
                name: format!("operator {}", return_type.name.name),
                span: word.to(return_type.span),
            },
            return_type,
            params: Vec::new(),
            return_bindings: Bindings::default(),
            body: None,
            span: start,
        })?;
        items.push(Item::Function(function));
        Ok(())
    }

    /// The name of a function or a variable: `x`, `S::f` or `operator+`. After
    /// `template<>`, also the arguments in `f<int>` or `S<int>::f`.
    fn declared_name(
        &mut self,
        template: Option<&[TemplateParam]>,
    ) -> PResult<(Ident, Option<Vec<TypeArg>>)> {
        if self.at_word("operator") {
            let name = self.operator()?;
            if !self.in_struct {
                return Err(self.error(name.span, "only a struct can overload an operator"));
            }
            return Ok((name, None));
        }
        let mut name = self.ident()?;
        let mut args = None;
        if let Some(params) = template {
            let given = if self.at(Punct::Lt) {
                self.template_args()?.0
            } else {
                Vec::new()
            };
            if params.is_empty() {
                args = Some(given);
            } else if !given.is_empty() && !are_params(&given, params) {
                let message = "a partial specialization must be a struct";
                return Err(self.error(name.span, message));
            }
        }
        while self.eat(Punct::ColonColon) {
            let part = if self.at_word("operator") {
                self.operator()?
            } else {
                self.ident()?
            };
            name = join(name, part);
        }
        Ok((name, args))
    }

    /// `operator+` and the other operators that a struct can overload.
    pub(super) fn operator(&mut self) -> PResult<Ident> {
        let start = self.here();
        self.pos += 1;
        let name = match self.peek().map(|t| t.kind) {
            Some(TokenKind::Punct(Punct::LParen)) => {
                self.pos += 1;
                self.expect(Punct::RParen)?;
                "operator()".to_string()
            }
            Some(TokenKind::Punct(Punct::LBracket)) => {
                self.pos += 1;
                self.expect(Punct::RBracket)?;
                "operator[]".to_string()
            }
            Some(TokenKind::Punct(p)) if OVERLOADS.contains(&p) => {
                self.pos += 1;
                format!("operator{}", p.as_str())
            }
            _ => return Err(self.expected("an operator that a struct can overload")),
        };
        Ok(Ident {
            name,
            span: self.since(start),
        })
    }

    // Types.

    /// The type of a declaration. A type that is defined here goes to `items`.
    fn declared_type(&mut self, items: &mut Vec<Item>) -> PResult<TypeRef> {
        if !self.at_type_definition() {
            return self.type_ref();
        }
        let name = if self.at_word("enum") {
            self.enum_item(items)?
        } else if self.at_word("interface") {
            self.interface(items)?
        } else {
            self.struct_item(items)?
        };
        Ok(TypeRef {
            span: name.span,
            name,
            args: Vec::new(),
        })
    }

    fn struct_item(&mut self, items: &mut Vec<Item>) -> PResult<Ident> {
        let mut def = self.struct_head(Vec::new())?;
        self.struct_body(&mut def)?;
        let name = def.name.clone();
        items.push(Item::Struct(def));
        Ok(name)
    }

    /// Returns the name of the enum, or of its underlying type when it has none.
    fn enum_item(&mut self, items: &mut Vec<Item>) -> PResult<Ident> {
        let def = self.enum_def()?;
        let base = || def.base.as_ref().map(|t| t.name.clone());
        let name = def.name.clone().or_else(base).unwrap_or(Ident {
            name: "int".to_string(),
            span: def.span,
        });
        items.push(Item::Enum(def));
        Ok(name)
    }

    /// The tokens from here define a struct, a class, an interface or an enum, and
    /// do not only name it as in `struct S s;`.
    pub(super) fn at_type_definition(&self) -> bool {
        if !["struct", "class", "interface", "enum"]
            .iter()
            .any(|w| self.at_word(w))
        {
            return false;
        }
        let is = |n: usize, punct| self.peek_at(n).is_some_and(|t| t.is(punct));
        let scoped = self.at_word("enum")
            && self
                .peek_at(1)
                .is_some_and(|t| t.is_word("class") || t.is_word("struct"));
        scoped
            || is(1, Punct::LBrace)
            || is(1, Punct::Colon)
            || is(1, Punct::LBracket)
            || is(2, Punct::LBrace)
            || is(2, Punct::Colon)
            || is(2, Punct::Lt)
    }

    /// A struct up to its body: `struct Name : Base`.
    fn struct_head(&mut self, template: Vec<TemplateParam>) -> PResult<StructDef> {
        let start = self.here();
        self.pos += 1;
        let attributes = self.attributes()?;
        let name = if self.at(Punct::LBrace) || self.at(Punct::Colon) {
            self.unnamed("struct", start)
        } else {
            let name = self.ident()?;
            self.declare_type(&name.name);
            name
        };
        if !template.is_empty() {
            self.declare_template(&name.name);
        }
        let specialization = if self.at(Punct::Lt) {
            Some(self.template_args()?.0)
        } else {
            None
        };
        let mut bases = Vec::new();
        if self.eat(Punct::Colon) {
            bases.push(self.type_ref()?);
            while self.eat(Punct::Comma) {
                bases.push(self.type_ref()?);
            }
        }
        Ok(StructDef {
            template,
            specialization,
            attributes,
            name,
            bases,
            fields: Vec::new(),
            methods: Vec::new(),
            nested: Vec::new(),
            span: start,
        })
    }

    fn struct_body(&mut self, def: &mut StructDef) -> PResult<()> {
        self.expect(Punct::LBrace)?;
        // The fields are in scope in the methods.
        let mark = self.vars.len();
        let outer = std::mem::replace(&mut self.in_struct, true);
        let id = self.outer_id(&def.name.name);
        self.path.push(id);
        let parsed = self.nested(|p| p.body_list(|p| p.member(def)));
        self.path.pop();
        self.in_struct = outer;
        self.end_scope(mark);
        def.span = self.since(def.span);
        parsed.map(|_| ())
    }

    /// One entry of a struct body.
    fn member(&mut self, def: &mut StructDef) -> PResult<()> {
        let start = self.here();
        let mut items = Vec::new();
        let parsed = self.item(&mut items);
        self.add_members(start, items, def);
        parsed
    }

    fn add_members(&mut self, start: Span, items: Vec<Item>, def: &mut StructDef) {
        for item in items {
            match item {
                Item::Variable(v) => {
                    if !v.modifiers.contains(&Modifier::Static) {
                        if v.modifiers.contains(&Modifier::Const) {
                            self.error(v.span, "a field cannot be `const`");
                        }
                        if let Some(d) = v.declarators.iter().find(|d| d.init.is_some()) {
                            self.error(d.span, "a field cannot have a value");
                        }
                    }
                    def.fields.push(v);
                }
                Item::Function(f) => def.methods.push(f),
                Item::Struct(_) | Item::Enum(_) | Item::Typedef(_) | Item::StaticAssert(_) => {
                    def.nested.push(item);
                }
                _ => {
                    self.error(start, "a struct can have only fields, methods and types");
                }
            }
        }
    }

    /// `interface Name { methods }`. Returns the name.
    fn interface(&mut self, items: &mut Vec<Item>) -> PResult<Ident> {
        let start = self.here();
        self.pos += 1;
        let name = self.ident()?;
        self.declare_type(&name.name);
        self.expect(Punct::LBrace)?;
        let mut inner = Vec::new();
        self.nested(|p| p.body_list(|p| p.item(&mut inner)))?;
        let mut methods = Vec::new();
        for item in inner {
            match item {
                Item::Function(f) if f.body.is_none() => methods.push(f),
                _ => {
                    self.error(
                        name.span,
                        "an interface can have only methods without a body",
                    );
                }
            }
        }
        items.push(Item::Interface(InterfaceDef {
            name: name.clone(),
            methods,
            span: self.since(start),
        }));
        Ok(name)
    }

    /// `enum [class] [Name] [: Type] { A [= value], ... }`. Unscoped enumerators
    /// are names in the enclosing scope.
    fn enum_def(&mut self) -> PResult<EnumDef> {
        let start = self.here();
        self.pos += 1;
        let scoped = self.eat_word("class") || self.eat_word("struct");
        let name = if scoped || !(self.at(Punct::LBrace) || self.at(Punct::Colon)) {
            let name = self.ident()?;
            self.declare_type(&name.name);
            Some(name)
        } else {
            None
        };
        let base = if self.eat(Punct::Colon) {
            Some(self.type_ref()?)
        } else {
            None
        };
        self.expect(Punct::LBrace)?;
        let mut enumerators = Vec::new();
        while !self.eat(Punct::RBrace) {
            let name = self.ident()?;
            let value = if self.eat(Punct::Eq) {
                Some(self.ternary()?)
            } else {
                None
            };
            enumerators.push(Enumerator {
                span: self.since(name.span),
                name,
                value,
            });
            if !self.eat(Punct::Comma) {
                self.expect(Punct::RBrace)?;
                break;
            }
        }
        if !scoped {
            for e in &enumerators {
                self.declare(&e.name.name);
            }
        }
        Ok(EnumDef {
            scoped,
            name,
            base,
            enumerators,
            span: self.since(start),
        })
    }

    /// `typedef T a, b[2];`
    fn typedef(&mut self, items: &mut Vec<Item>) -> PResult<()> {
        let start = self.here();
        self.pos += 1;
        let first = items.len();
        let mut modifiers = self.modifiers();
        let mut ty = self.declared_type(items)?;
        self.modifiers_after_type(&mut modifiers);
        self.add_layout(&mut modifiers, &ty);
        let mut names = Vec::new();
        loop {
            let name = self.ident()?;
            self.declare_type(&name.name);
            if self.has_no_layout(&modifiers, &ty) {
                self.declare_in(|p| &mut p.matrix_types, &name.name);
            }
            names.push((name, self.array_dims()?));
            if !self.eat(Punct::Comma) {
                break;
            }
        }
        self.expect(Punct::Semi)?;
        // `typedef struct { ... } S;` names the struct.
        if let (Some(Item::Struct(def)), (name, [])) =
            (items.get_mut(first), (&names[0].0, &names[0].1[..]))
            && ty.name.name.starts_with('<')
            && modifiers.is_empty()
        {
            def.name = name.clone();
            ty.name = name.clone();
            names.remove(0);
        }
        if !names.is_empty() {
            items.push(Item::Typedef(Typedef {
                template: Vec::new(),
                modifiers,
                ty,
                names,
                span: self.since(start),
            }));
        }
        Ok(())
    }

    /// `using Name = T;`, `using namespace N;` or `using N::x;`
    fn using(&mut self, template: Vec<TemplateParam>, items: &mut Vec<Item>) -> PResult<()> {
        let start = self.here();
        self.pos += 1;
        if !self.is_at(self.pos + 1, Punct::Eq) {
            let namespace = self.eat_word("namespace");
            self.eat_word("typename");
            let name = self.type_name()?;
            self.expect(Punct::Semi)?;
            items.push(Item::Using(Using {
                namespace,
                name,
                span: self.since(start),
            }));
            return Ok(());
        }
        let name = self.ident()?;
        self.pos += 1;
        let modifiers = self.modifiers();
        let ty = self.type_ref()?;
        let array = self.array_dims()?;
        self.expect(Punct::Semi)?;
        self.declare_type(&name.name);
        if !template.is_empty() {
            self.declare_template(&name.name);
        }
        items.push(Item::Typedef(Typedef {
            template,
            modifiers,
            ty,
            names: vec![(name, array)],
            span: self.since(start),
        }));
        Ok(())
    }

    // Templates.

    /// `template<...>` and the function or struct after it.
    fn template(&mut self, items: &mut Vec<Item>) -> PResult<()> {
        let start = self.here();
        self.pos += 1;
        if !self.at(Punct::Lt) {
            return Err(self.error(start, "explicit instantiations are not supported"));
        }
        self.pos += 1;
        let mark = self.vars.len();
        let mut types = Vec::new();
        let parsed = self.templated(&mut types, items);
        for name in types {
            self.types.remove(&name);
        }
        self.end_scope(mark);
        parsed
    }

    /// The parameters after `template<`, and the declaration. The names of the type
    /// parameters go to `types`: they are types only in this declaration.
    fn templated(&mut self, types: &mut Vec<String>, items: &mut Vec<Item>) -> PResult<()> {
        let start = self.here();
        let mut params = Vec::new();
        while self.eat_gt().is_none() {
            if !params.is_empty() {
                self.expect(Punct::Comma)?;
            }
            params.push(self.template_param(types)?);
        }
        if self.at_word("using") {
            return self.using(params, items);
        }
        if !self.at_word("struct") && !self.at_word("class") {
            return self.declaration(start, Vec::new(), Some(params), items);
        }
        if self.at_type_definition() {
            let is_special = params.is_empty();
            let mut def = self.struct_head(params)?;
            if is_special && def.specialization.is_none() {
                let message = "the specialization of a struct needs its arguments";
                return Err(self.error(def.name.span, message));
            }
            // `struct S<int>;` declares a specialization that is defined later.
            if def.specialization.is_none() || !self.at(Punct::Semi) {
                self.struct_body(&mut def)?;
                items.push(Item::Struct(def));
            }
        } else {
            self.pos += 1;
            let name = self.ident()?;
            self.declare_type(&name.name);
            self.declare_template(&name.name);
        }
        self.expect(Punct::Semi)
    }

    /// `typename T`, `class T = float` or `uint N = 4`. The name can be left out.
    fn template_param(&mut self, types: &mut Vec<String>) -> PResult<TemplateParam> {
        let start = self.here();
        if self.at_word("template") {
            return Err(self.error(start, "template template parameters are not supported"));
        }
        let ty = if self.eat_word("typename") || self.eat_word("class") {
            None
        } else {
            Some(self.type_ref()?)
        };
        let name = if self.at_name() {
            Some(self.ident()?)
        } else {
            None
        };
        if let Some(name) = &name {
            if ty.is_some() {
                self.declare(&name.name);
            } else if !self.types.contains_key(&name.name) {
                self.types.insert(name.name.clone(), HashSet::new());
                types.push(name.name.clone());
            }
        }
        let default = if self.eat(Punct::Eq) {
            Some(self.in_angles(Self::type_arg)?)
        } else {
            None
        };
        Ok(TemplateParam {
            name,
            ty,
            default,
            span: self.since(start),
        })
    }

    // Functions, buffers and variables.

    /// The rest of a function after its name. A `;` or a `,` after a function without
    /// a body stays.
    fn function(&mut self, mut function: Function) -> PResult<Function> {
        if !function.template.is_empty() {
            self.declare_template(&function.name.name);
        }
        let mark = self.vars.len();
        let parsed = self.nested(|p| p.function_rest(&mut function));
        self.end_scope(mark);
        parsed?;
        function.span = self.since(function.span);
        Ok(function)
    }

    fn function_rest(&mut self, function: &mut Function) -> PResult<()> {
        self.expect(Punct::LParen)?;
        if self.at_word("void") && self.peek_at(1).is_some_and(|t| t.is(Punct::RParen)) {
            self.pos += 1;
        }
        if !self.eat(Punct::RParen) {
            loop {
                function.params.push(self.param()?);
                if self.eat(Punct::RParen) {
                    break;
                }
                self.expect(Punct::Comma)?;
            }
        }
        // A `const` method does not change its object.
        if self.in_struct || function.name.name.contains("::") {
            self.eat_word("const");
        }
        function.attributes.extend(self.attributes()?);
        function.return_bindings = self.bindings()?;
        if self.at(Punct::Lt) {
            self.annotations()?;
        }
        if !self.at(Punct::Semi) && !self.at(Punct::Comma) {
            let in_struct = std::mem::replace(&mut self.in_struct, false);
            let body = self.block();
            self.in_struct = in_struct;
            function.body = Some(body?);
        }
        Ok(())
    }

    fn param(&mut self) -> PResult<Param> {
        let start = self.here();
        let mut attributes = self.attributes()?;
        let mut modifiers = self.modifiers();
        let ty = self.type_ref()?;
        if self.eat_word("const") {
            modifiers.push(Modifier::Const);
        }
        let name = if self.at_name() {
            Some(self.ident()?)
        } else {
            None
        };
        if ty.name.name == "void" {
            return Err(self.error(ty.span, "a parameter cannot have the type `void`"));
        }
        if let Some(name) = &name {
            self.declare(&name.name);
        }
        let array = self.array_dims()?;
        attributes.extend(self.attributes()?);
        let bindings = self.bindings()?;
        if self.at(Punct::Lt) {
            self.annotations()?;
        }
        let default = if self.eat(Punct::Eq) {
            Some(self.assign()?)
        } else {
            None
        };
        Ok(Param {
            attributes,
            modifiers,
            ty,
            name,
            array,
            bindings,
            default,
            span: self.since(start),
        })
    }

    /// `cbuffer Name : register(b0) { members }`. The types and the static variables in
    /// it come before it, and its functions and inner buffers after it: they are
    /// ordinary global declarations.
    fn buffer(
        &mut self,
        start: Span,
        attributes: Vec<Attribute>,
        items: &mut Vec<Item>,
    ) -> PResult<()> {
        let kind = if self.eat_word("cbuffer") {
            BufferKind::Constant
        } else {
            self.pos += 1;
            BufferKind::Texture
        };
        let name = self.ident()?;
        let bindings = self.bindings()?;
        if self.at(Punct::Lt) {
            self.annotations()?;
        }
        self.expect(Punct::LBrace)?;
        let mut inner = Vec::new();
        self.nested(|p| p.body_list(|p| p.item(&mut inner)))?;
        let mut members = Vec::new();
        let mut after = Vec::new();
        for item in inner {
            match item {
                Item::Variable(v) if !v.modifiers.contains(&Modifier::Static) => members.push(v),
                Item::Function(_) | Item::Buffer(_) => after.push(item),
                _ => items.push(item),
            }
        }
        items.push(Item::Buffer(BufferBlock {
            attributes,
            kind,
            name,
            bindings,
            members,
            span: self.since(start),
        }));
        items.append(&mut after);
        Ok(())
    }

    /// The rest of a variable after its name. Attributes after the name go to
    /// `attributes`.
    fn declarator(&mut self, name: Ident, attributes: &mut Vec<Attribute>) -> PResult<Declarator> {
        let array = self.array_dims()?;
        attributes.append(&mut self.attributes()?);
        let bits = if self.at_bits() {
            if self.fxc {
                return Err(self.error(name.span, "a bit field needs HLSL 2021"));
            }
            self.pos += 1;
            Some(self.ternary()?)
        } else {
            None
        };
        let bindings = match bits {
            Some(_) => Bindings::default(),
            None => self.bindings()?,
        };
        let annotations = if self.at(Punct::Lt) {
            Some(self.annotations()?)
        } else {
            None
        };
        let init = if self.eat(Punct::Eq) {
            Some(self.initializer()?)
        } else if self.at(Punct::LBrace) {
            Some(self.states()?)
        } else {
            None
        };
        Ok(Declarator {
            span: self.since(name.span),
            name,
            array,
            bits,
            bindings,
            annotations,
            init,
        })
    }

    /// The width of a bit field comes next. A name after the `:` is a semantic.
    fn at_bits(&self) -> bool {
        let width = |t: &Token| t.kind == TokenKind::Int || t.is(Punct::LParen);
        self.in_struct && self.at(Punct::Colon) && self.peek_at(1).is_some_and(width)
    }

    /// A name that no program can write.
    fn unnamed(&mut self, what: &str, span: Span) -> Ident {
        self.unnamed += 1;
        Ident {
            name: format!("<unnamed {what} {}>", self.unnamed),
            span,
        }
    }

    /// The `[n]` and `[]` after a name. A `[[` starts an attribute.
    pub(super) fn array_dims(&mut self) -> PResult<Vec<Option<Expr>>> {
        let mut dims = Vec::new();
        while self.at(Punct::LBracket) && !self.peek_at(1).is_some_and(|t| t.is(Punct::LBracket)) {
            self.pos += 1;
            if self.eat(Punct::RBracket) {
                dims.push(None);
            } else {
                dims.push(Some(self.ternary()?));
                self.expect(Punct::RBracket)?;
            }
        }
        Ok(dims)
    }
}
