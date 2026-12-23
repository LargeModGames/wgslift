//! Constant tables at module scope, with at most as many values as WGSL takes.

use std::collections::{BTreeMap, HashMap, HashSet};

use wgslift_syntax::Diagnostic;

use super::{
    fold, read_locals, retain_stmts, visit_block, visit_block_mut, visit_expr, visit_expr_mut,
    visit_module_mut,
};
use crate::ir::{
    Arg, BinaryOp, Expr, ExprKind, Function, Global, Literal, Local, Module, Param, Root, Space,
    Stmt,
};
use crate::needs::{MAX_VALUE_BYTES, size_of};
use crate::types::Type;
use crate::wgsl::written_locals;

/// A table with at most so many scalars or vectors stays in its function: FXC is as fast with
/// it, and DXC reads it up to three times as fast there.
const SMALL: u32 = 4;

/// The most values in an array constructor of WGSL.
const MAX_VALUES: u32 = 2047;

/// Moves the constant arrays that a function reads out of it. FXC, which wgpu uses for
/// Direct3D 12, fills an array in a function again in each call, but not a small one.
pub(super) fn move_tables(module: &mut Module) {
    let Module {
        functions, globals, ..
    } = module;
    for f in functions {
        let is_table = |ty: &Type| match ty {
            Type::Array(element, len) => {
                *len > SMALL || !matches!(**element, Type::Scalar(_) | Type::Vector(..))
            }
            _ => false,
        };
        if !f.locals.iter().any(|l| is_table(&l.ty)) {
            continue;
        }
        let (mut read, mut written) = (HashSet::new(), HashSet::new());
        read_locals(&f.body, &mut read);
        written_locals(&f.body, &mut written);
        // An unrolled loop declares a local once for each pass, with values of its own.
        let mut values: BTreeMap<usize, Option<Expr>> = BTreeMap::new();
        retain_stmts(&mut f.body, &mut |s| {
            if let Stmt::Local { id, init } = s {
                let value = init.as_ref().filter(|value| {
                    is_table(&value.ty)
                        && read.contains(id)
                        && !written.contains(id)
                        && is_constant(value)
                });
                values
                    .entry(*id)
                    .and_modify(|first| {
                        if first.as_ref() != value {
                            *first = None;
                        }
                    })
                    .or_insert_with(|| value.cloned());
            }
            true
        });
        let mut moved = HashMap::new();
        for (id, value) in values {
            let Some(value) = value else { continue };
            let is_same = |g: &Global| g.space == Space::Const && g.init.as_ref() == Some(&value);
            let g = globals.iter().position(is_same).unwrap_or_else(|| {
                let name = f.locals[id].name.as_str();
                let mut global = Global::new(name, value.ty.clone(), Space::Const, f.span);
                global.init = Some(value);
                globals.push(global);
                globals.len() - 1
            });
            moved.insert(id, g);
        }
        if moved.is_empty() {
            continue;
        }
        retain_stmts(
            &mut f.body,
            &mut |s| !matches!(s, Stmt::Local { id, .. } if moved.contains_key(id)),
        );
        visit_block_mut(
            &mut f.body,
            &|e| {
                if let ExprKind::Var(root) = &mut e.kind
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

/// Cuts each constant table that is too large for WGSL into several, which a new function reads.
pub(super) fn split_tables(module: &mut Module) -> Result<(), Diagnostic> {
    for g in 0..module.globals.len() {
        let table = &module.globals[g];
        if let (Type::Array(element, len), Space::Const) = (&table.ty, table.space)
            && let Some(ExprKind::Construct(values)) = table.init.as_ref().map(|v| &v.kind)
        {
            let (align, size) = size_of(element, module);
            let fits = (MAX_VALUE_BYTES / size.next_multiple_of(align)).clamp(1, MAX_VALUES);
            if *len <= fits || values.is_empty() {
                continue;
            }
            let (element, values) = (element.clone(), values.clone());
            put_elements(module, g, &values);
            if !only_indexed(module, g) {
                continue;
            }
            let table = &module.globals[g];
            let parts = values.chunks(fits as usize).map(|values| {
                let ty = Type::Array(element.clone(), values.len() as u32);
                let mut part = Global::new(&table.name, ty.clone(), Space::Const, table.span);
                part.init = Some(Expr {
                    kind: ExprKind::Construct(values.to_vec()),
                    ty,
                });
                part
            });
            let parts: Vec<Global> = parts.collect();
            let places: Vec<usize> = std::iter::once(g)
                .chain(module.globals.len()..)
                .take(parts.len())
                .collect();
            let reader = reader(&parts, &places, fits, &element);
            read_with(module, g, module.functions.len());
            module.functions.push(reader);
            let mut parts = parts.into_iter();
            module.globals[g] = parts.next().expect("a table with values");
            module.globals.extend(parts);
        }
    }
    let is_large = |e: &Expr| matches!(&e.kind, ExprKind::Construct(values) if values.len() > MAX_VALUES as usize);
    let mut large = None;
    for g in &module.globals {
        for value in g.init.iter().chain(&g.entry_init) {
            visit_expr(value, &mut |e| {
                large = large.or(is_large(e).then_some(g.span))
            });
        }
    }
    for f in &module.functions {
        let mut find = |e: &Expr| large = large.or(is_large(e).then_some(f.span));
        visit_block(&f.body, &mut find, &mut |_| {});
    }
    match large {
        Some(span) => Err(Diagnostic::unsupported(
            span,
            format!(
                "an array with more than {MAX_VALUES} values is supported only as a constant \
                 that functions read with an index"
            ),
        )),
        None => Ok(()),
    }
}

/// Puts the `values` of the table `g` into the constants that read it with a constant.
fn put_elements(module: &mut Module, g: usize, values: &[Expr]) {
    for constant in (0..module.globals.len()).filter(|c| *c != g) {
        let Some(mut init) = module.globals[constant].init.take() else {
            continue;
        };
        visit_expr_mut(&mut init, &|e| {
            if let ExprKind::Index(table, i) = &e.kind
                && table.kind == ExprKind::Var(Root::Global(g))
                && let Some(i) = fold::value(i, module, None)
                && let Some(value) = fold::index(&i).and_then(|i| values.get(i))
            {
                *e = value.clone();
            }
        });
        module.globals[constant].init = Some(init);
    }
}

/// The functions and the entry point use the table `g` only with an index, and no constant
/// uses it.
fn only_indexed(module: &Module, g: usize) -> bool {
    let table = ExprKind::Var(Root::Global(g));
    let (mut uses, mut indexed) = (0, 0);
    let mut count = |e: &Expr| match &e.kind {
        kind if *kind == table => uses += 1,
        ExprKind::Index(t, _) if t.kind == table => indexed += 1,
        _ => {}
    };
    for value in module.globals.iter().filter_map(|g| g.entry_init.as_ref()) {
        visit_expr(value, &mut count);
    }
    for f in &module.functions {
        visit_block(&f.body, &mut count, &mut |_| {});
    }
    let mut in_constant = false;
    for value in module.globals.iter().filter_map(|g| g.init.as_ref()) {
        visit_expr(value, &mut |e| in_constant |= e.kind == table);
    }
    uses == indexed && !in_constant
}

/// The function that gives an element of a table in `parts` with `fits` elements each, which
/// are the globals `places`.
fn reader(parts: &[Global], places: &[usize], fits: u32, element: &Type) -> Function {
    let i = || Expr::var(Root::Local(0), Type::UINT);
    let binary = |op, value, ty| Expr {
        kind: ExprKind::Binary(op, Box::new(i()), Box::new(Expr::uint(value))),
        ty,
    };
    let mut body = Vec::new();
    for (p, part) in parts.iter().enumerate() {
        let start = p as u32 * fits;
        let index = if p == 0 {
            i()
        } else {
            binary(BinaryOp::Sub, start, Type::UINT)
        };
        let value = Expr::var(Root::Global(places[p]), part.ty.clone()).at(index);
        let give = Stmt::Return(Some(value));
        body.push(if p + 1 == parts.len() {
            give
        } else {
            let inside = binary(BinaryOp::Lt, start + fits, Type::BOOL);
            Stmt::If(inside, vec![give], Vec::new())
        });
    }
    Function {
        name: format!("{}_at", parts[0].name),
        params: vec![Param::new(0)],
        ret: element.clone(),
        ret_semantic: None,
        ret_column_major: false,
        ret_precise: false,
        locals: vec![Local {
            name: "i".to_string(),
            ty: Type::UINT,
            written: false,
        }],
        body,
        span: parts[0].span,
    }
}

/// Reads the elements of the table `g` with the function `reader`.
fn read_with(module: &mut Module, g: usize, reader: usize) {
    visit_module_mut(module, &|e| {
        if let ExprKind::Index(table, i) = &mut e.kind
            && table.kind == ExprKind::Var(Root::Global(g))
        {
            let i = std::mem::replace(&mut **i, Expr::uint(0));
            let i = match i.kind {
                ExprKind::Literal(Literal::Int(value)) => Expr::uint(value as u32),
                _ if i.ty == Type::UINT => i,
                _ => Expr {
                    kind: ExprKind::Convert(Box::new(i)),
                    ty: Type::UINT,
                },
            };
            e.kind = ExprKind::Call(reader, vec![Arg::Value(i)]);
        }
    });
}
