//! The parts of effect files: techniques, state blocks, shader values and annotations.

use super::*;

impl Parser<'_> {
    /// A technique or a group of techniques comes next. The words are names when no
    /// block follows.
    pub(super) fn at_technique(&self) -> bool {
        let is_word = |t: &Token| t.kind == TokenKind::Ident;
        let Some(t) = self.peek().filter(|t| is_word(t)) else {
            return false;
        };
        let named = self.pos + 1 + usize::from(self.peek_at(1).is_some_and(is_word));
        (t.text.eq_ignore_ascii_case("technique")
            || ["technique10", "technique11", "fxgroup"].contains(&t.text.as_str()))
            && (self.is_at(named, Punct::LBrace) || self.is_at(named, Punct::Lt))
    }

    /// `technique Name <annotations> { passes }`
    pub(super) fn technique(&mut self, items: &mut Vec<Item>) -> PResult<()> {
        let start = self.here();
        while !self.at(Punct::LBrace) && !self.at(Punct::Lt) {
            self.pos += 1;
        }
        if self.at(Punct::Lt) {
            self.annotations()?;
        }
        self.skip_block()?;
        items.push(Item::Technique(self.since(start)));
        Ok(())
    }

    /// Skips a `{}` block.
    pub(super) fn skip_block(&mut self) -> PResult<()> {
        self.expect(Punct::LBrace)?;
        let mut depth = 1usize;
        while depth > 0 {
            let Some(t) = self.peek() else {
                return Err(self.expected("`}`"));
            };
            match t.kind {
                TokenKind::Punct(Punct::LBrace) => depth += 1,
                TokenKind::Punct(Punct::RBrace) => depth -= 1,
                _ => {}
            }
            self.pos += 1;
        }
        Ok(())
    }

    /// Skips an annotation block `<...>` and returns its span. Each entry ends in
    /// `;`, so only a `>` where an entry would start closes the block.
    pub(super) fn annotations(&mut self) -> PResult<Span> {
        let start = self.here();
        self.pos += 1;
        let mut depth = 0usize;
        let mut entry_start = true;
        while let Some(t) = self.peek() {
            let kind = t.kind;
            self.pos += 1;
            match kind {
                TokenKind::Punct(Punct::Gt) if entry_start => return Ok(self.since(start)),
                TokenKind::Punct(Punct::LParen | Punct::LBracket | Punct::LBrace) => depth += 1,
                TokenKind::Punct(Punct::RParen | Punct::RBracket | Punct::RBrace) => {
                    depth = depth.saturating_sub(1);
                }
                _ => {}
            }
            entry_start = depth == 0 && kind == TokenKind::Punct(Punct::Semi);
        }
        Err(self.expected("`>` to close the annotations"))
    }

    /// `{ Name = value;` comes next: the states of an object, not a list of values, where
    /// `{ name = value,` is an assignment.
    pub(super) fn at_states(&self) -> bool {
        let starts = self.at(Punct::LBrace)
            && self.peek_at(1).is_some_and(|t| t.kind == TokenKind::Ident)
            && (self.is_at(self.pos + 2, Punct::Eq)
                || self.is_at(self.pos + 2, Punct::LBracket)
                    && self.is_at(self.pos + 4, Punct::RBracket)
                    && self.is_at(self.pos + 5, Punct::Eq));
        let mut depth = 0;
        starts
            && self.tokens[self.pos + 1..].iter().find_map(|t| {
                match t.kind {
                    TokenKind::Punct(Punct::LParen | Punct::LBracket | Punct::LBrace) => depth += 1,
                    TokenKind::Punct(Punct::Semi) if depth == 0 => return Some(true),
                    TokenKind::Punct(Punct::Comma) if depth == 0 => return Some(false),
                    TokenKind::Punct(Punct::RParen | Punct::RBracket | Punct::RBrace) => {
                        depth -= 1;
                        return (depth < 0).then_some(false);
                    }
                    _ => {}
                }
                None
            }) == Some(true)
    }

    /// The states of an object, `{ Name = value; ... }`, or of each object in an array,
    /// `{ { ... }, { ... } }`.
    pub(super) fn states(&mut self) -> PResult<Initializer> {
        let start = self.here();
        self.expect(Punct::LBrace)?;
        if !self.at(Punct::LBrace) {
            let mut states = Vec::new();
            self.body_list(|p| {
                if !p.eat(Punct::Semi) {
                    states.push(p.state()?);
                }
                Ok(())
            })?;
            return Ok(Initializer::SamplerState(states, self.since(start)));
        }
        let mut list = Vec::new();
        while !self.eat(Punct::RBrace) {
            list.push(self.nested(Self::states)?);
            if !self.eat(Punct::Comma) {
                self.expect(Punct::RBrace)?;
                break;
            }
        }
        Ok(Initializer::List(list, self.since(start)))
    }

    /// `Name = value;` or `Name[1] = value;`
    fn state(&mut self) -> PResult<StateAssignment> {
        let name = self.word()?;
        let index = if self.eat(Punct::LBracket) {
            let index = self.ternary()?;
            self.expect(Punct::RBracket)?;
            Some(index)
        } else {
            None
        };
        self.expect(Punct::Eq)?;
        let value = self.state_value()?;
        self.expect(Punct::Semi)?;
        Ok(StateAssignment {
            span: self.since(name.span),
            name,
            index,
            value,
        })
    }

    fn state_value(&mut self) -> PResult<Expr> {
        let start = self.here();
        if self.eat(Punct::Lt) {
            let texture = self.ident()?;
            if self.eat_gt().is_none() {
                return Err(self.expected("`>`"));
            }
            return self.node(ExprKind::Ident(texture.name), self.since(start), 0);
        }
        if self.eat(Punct::LBrace) {
            let mut list = Vec::new();
            while !self.eat(Punct::RBrace) {
                list.push(self.assign()?);
                if !self.eat(Punct::Comma) {
                    self.expect(Punct::RBrace)?;
                    break;
                }
            }
            let depth = self.tree_depth;
            return self.node(ExprKind::Comma(list), self.since(start), depth);
        }
        // A reserved word can be a value here: `MinFilter = linear;`.
        let word = self
            .peek()
            .filter(|t| t.kind == TokenKind::Ident && is_reserved(&t.text));
        if word.is_some_and(|t| t.text != "true" && t.text != "false")
            && self.is_at(self.pos + 1, Punct::Semi)
        {
            let word = self.word()?;
            return self.node(ExprKind::Ident(word.name), word.span, 0);
        }
        self.assign()
    }

    /// `compile vs_3_0 f(1)`, as the call `compile(vs_3_0, f(1))`.
    pub(super) fn compiled_shader(&mut self) -> PResult<Expr> {
        let compile = self.word()?;
        let profile = self.word()?;
        let start = compile.span;
        let function = self.unary()?;
        let depth = self.tree_depth;
        let name = |ident: Ident| Expr {
            kind: ExprKind::Ident(ident.name),
            span: ident.span,
        };
        let args = vec![name(profile), function];
        self.node(
            ExprKind::Call(Box::new(name(compile)), args),
            self.since(start),
            depth + 1,
        )
    }

    /// `asm { ... }`, as the name `asm` with the span of the block.
    pub(super) fn asm_block(&mut self) -> PResult<Expr> {
        let asm = self.word()?;
        self.skip_block()?;
        self.node(ExprKind::Ident(asm.name), self.since(asm.span), 0)
    }
}
