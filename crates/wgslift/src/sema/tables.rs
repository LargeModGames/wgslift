//! Constant tables at module scope, with at most as many values as WGSL takes.

use std::collections::{HashMap, HashSet};

use wgslift_syntax::Diagnostic;

use super::{read_locals, retain_stmts, visit_block, visit_expr, visit_module_mut, zero};
use crate::ir::{
    Arg, BinaryOp, Expr, ExprKind, Function, Global, Literal, Local, Module, Param, Root, Space,
    Stmt,
};
use crate::types::Type;
use crate::wgsl::written_locals;

/// The most values in an array constructor of WGSL.
const MAX_VALUES: usize = 2047;

/// The binary logarithm of the number of elements in each part of a larger table.
const PART_BITS: u32 = 10;

/// Moves the constant arrays that a function reads out of it. The HLSL that naga writes for an
/// array in a function builds it again in each call.
pub(super) fn move_tables(module: &mut Module) {
    let Module {
        functions, globals, ..
    } = module;
    for f in functions {
        if !f.locals.iter().any(|l| matches!(l.ty, Type::Array(..))) {
            continue;
        }
        let (mut read, mut written) = (HashSet::new(), HashSet::new());
        read_locals(&f.body, &mut read);
        written_locals(&f.body, &mut written);
        let mut moved = HashMap::new();
        retain_stmts(&mut f.body, &mut |s| {
            let Stmt::Local {
                id,
                init: Some(value),
            } = s
            else {
                return true;
            };
            if !matches!(value.ty, Type::Array(..)) || written.contains(id) || !is_constant(value) {
                return true;
            }
            if !read.contains(id) {
                return false;
            }
            let same = |g: &Global| g.space == Space::Const && g.init.as_ref() == Some(value);
            let g = globals.iter().position(same).unwrap_or_else(|| {
                let name = f.locals[*id].name.as_str();
                let mut global = Global::new(name, value.ty.clone(), Space::Const, f.span);
                global.init = Some(value.clone());
                globals.push(global);
                globals.len() - 1
            });
            moved.insert(*id, g);
            false
        });
        if !moved.is_empty() {
            super::visit_block_mut(
                &mut f.body,
                &|e| {
                    if let ExprKind::Var(root @ Root::Local(_)) = &mut e.kind
                        && let Root::Local(id) = root
                        && let Some(g) = moved.get(id)
                    {
                        *root = Root::Global(*g);
                    }
                },
                &|_| {},
            );
        }
    }
}

/// `e` has only numbers that WGSL can write in a constant.
fn is_constant(e: &Expr) -> bool {
    let mut constant = true;
    visit_expr(e, &mut |e| {
        constant &= match &e.kind {
            ExprKind::Literal(Literal::Float(f)) => f.is_finite(),
            ExprKind::Literal(_) | ExprKind::Construct(_) | ExprKind::Splat(_) => true,
            _ => false,
        };
    });
    constant
}

/// Cuts each constant table that is too large for WGSL into parts, which a new function reads.
pub(super) fn split_tables(module: &mut Module) -> Result<(), Diagnostic> {
    let mut split = HashSet::new();
    for g in 0..module.globals.len() {
        let global = &mut module.globals[g];
        if let (Type::Array(element, _), Space::Const) = (&global.ty, global.space)
            && let Some(ExprKind::Construct(values)) = global.init.as_mut().map(|v| &mut v.kind)
            && values.len() > MAX_VALUES
        {
            let element = (**element).clone();
            let mut values = std::mem::take(values);
            values.resize(
                values.len().next_multiple_of(1 << PART_BITS),
                zero(&element),
            );
            let part = Type::Array(Box::new(element.clone()), 1 << PART_BITS);
            let parts = values.chunks(1 << PART_BITS).map(|values| Expr {
                kind: ExprKind::Construct(values.to_vec()),
                ty: part.clone(),
            });
            let parts: Vec<Expr> = parts.collect();
            global.ty = Type::Array(Box::new(part), parts.len() as u32);
            global.init = Some(Expr {
                kind: ExprKind::Construct(parts),
                ty: global.ty.clone(),
            });
            let reader = reader(g, global, element);
            read_with(module, g, module.functions.len());
            module.functions.push(reader);
            split.insert(g);
        }
    }
    let is_large = |e: &Expr| match &e.kind {
        ExprKind::Construct(values) => values.len() > MAX_VALUES && matches!(e.ty, Type::Array(..)),
        // The whole table, and not an element.
        ExprKind::Var(Root::Global(g)) => split.contains(g) && e.ty != module.globals[*g].ty,
        _ => false,
    };
    let message = || {
        format!(
            "an array with more than {MAX_VALUES} values is supported only as a constant that \
             is read with an index"
        )
    };
    for g in &module.globals {
        for value in g.init.iter().chain(&g.entry_init) {
            let mut found = false;
            visit_expr(value, &mut |e| found |= is_large(e));
            if found {
                return Err(Diagnostic::unsupported(g.span, message()));
            }
        }
    }
    for f in &module.functions {
        let mut found = false;
        visit_block(&f.body, &mut |e| found |= is_large(e), &mut |_| {});
        if found {
            return Err(Diagnostic::unsupported(f.span, message()));
        }
    }
    Ok(())
}

/// The function that gives an element of the table `g`.
fn reader(g: usize, table: &Global, element: Type) -> Function {
    let i = |op, value| Expr {
        kind: ExprKind::Binary(
            op,
            Box::new(Expr::var(Root::Local(0), Type::UINT)),
            Box::new(Expr::uint(value)),
        ),
        ty: Type::UINT,
    };
    let part = Expr::var(Root::Global(g), table.ty.clone()).at(i(BinaryOp::Shr, PART_BITS));
    let value = part.at(i(BinaryOp::And, (1 << PART_BITS) - 1));
    Function {
        name: format!("{}_at", table.name),
        params: vec![Param::new(0)],
        ret: element,
        ret_semantic: None,
        ret_column_major: false,
        locals: vec![Local {
            name: "i".to_string(),
            ty: Type::UINT,
            written: false,
        }],
        body: vec![Stmt::Return(Some(value))],
        span: table.span,
    }
}

/// Reads the elements of the table `g` with the function `reader`.
fn read_with(module: &mut Module, g: usize, reader: usize) {
    visit_module_mut(module, &|e| {
        if let ExprKind::Index(table, i) = &mut e.kind
            && matches!(table.kind, ExprKind::Var(Root::Global(t)) if t == g)
        {
            let i = std::mem::replace(&mut **i, Expr::uint(0));
            let i = match i.ty {
                Type::UINT => i,
                _ => Expr {
                    kind: ExprKind::Convert(Box::new(i)),
                    ty: Type::UINT,
                },
            };
            e.kind = ExprKind::Call(reader, vec![Arg::Value(i)]);
        }
    });
}
