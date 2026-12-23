//! The WGSL printer: typed IR to WGSL text and reflection.

mod body;
mod entry;
mod names;
#[cfg(test)]
mod tests;

use std::collections::BTreeSet;
use std::fmt::Write;
use std::rc::Rc;

use wgslift_syntax::Diagnostic;

use crate::ir::{self, ExprKind, Literal, Root, Space};
use crate::reflection::{Feature, IoBinding};
use crate::types::{Resource, Type};
use crate::{Stage, Target, Uniformity};

use body::Body;
pub(crate) use body::written_locals;
use names::Namer;

/// Settings for the printer.
pub(crate) struct PrintOptions<'a> {
    /// The stage of the entry point.
    pub stage: Stage,
    /// The uniformity policy.
    pub uniformity: Uniformity,
    /// The loop budget of one invocation.
    pub loop_limit: Option<u32>,
    /// The features of the module, which can need a directive.
    pub features: &'a [Feature],
    /// Who reads the text.
    pub target: Target,
}

impl PrintOptions<'_> {
    /// The entry point counts the lanes to get the lane index: naga has no
    /// `subgroup_invocation_id` for a workgroup with a height or a depth.
    pub fn counts_lanes(&self, module: &ir::Module) -> bool {
        let [_, y, z] = module.workgroup_size.unwrap_or([1; 3]);
        self.target == Target::Naga && (y > 1 || z > 1)
    }
}

/// The text of a module and its interface.
#[derive(Default)]
pub(crate) struct Printed {
    pub wgsl: String,
    /// The name of the entry point.
    pub entry_point: String,
    pub inputs: Vec<IoBinding>,
    pub outputs: Vec<IoBinding>,
}

/// Reports the functions whose statements nest deeper than WGSL allows.
pub(crate) fn check_nesting(module: &ir::Module, diagnostics: &mut Vec<Diagnostic>) {
    for f in &module.functions {
        if body::nesting(&f.body) > body::MAX_NESTING {
            let message = format!("the statements of `{}` nest too deep for WGSL", f.name);
            diagnostics.push(Diagnostic::unsupported(f.span, message));
        }
    }
}

/// Prints `module` as WGSL.
pub(crate) fn print(module: &ir::Module, options: &PrintOptions<'_>) -> Printed {
    Printer::new(module, options.loop_limit).print(options)
}

/// Answers whether `block` runs a barrier. `functions` are those known to reach one.
fn holds_barrier(block: &[ir::Stmt], functions: &[bool]) -> bool {
    let mut found = false;
    let mut visit = |e: &ir::Expr| match &e.kind {
        ExprKind::Builtin(name, _) => found |= name.ends_with("Barrier"),
        ExprKind::Call(f, _) => found |= functions[*f],
        _ => {}
    };
    crate::sema::visit_block(block, &mut visit, &mut |_| {});
    found
}

/// The globals with an input value that each function reads, or passes to another one.
fn inputs(module: &ir::Module) -> Vec<Vec<usize>> {
    let mut inputs = vec![Vec::new(); module.functions.len()];
    let is_input = |g: &usize| module.globals[*g].builtin.is_some();
    if !(0..module.globals.len()).any(|g| is_input(&g)) {
        return inputs;
    }
    loop {
        let before = inputs.clone();
        for (i, f) in module.functions.iter().enumerate() {
            let mut needs = BTreeSet::new();
            let mut visit = |e: &ir::Expr| match &e.kind {
                ExprKind::Var(Root::Global(g)) => needs.extend(Some(*g).filter(is_input)),
                ExprKind::Call(f, _) => needs.extend(&before[*f]),
                _ => {}
            };
            crate::sema::visit_block(&f.body, &mut visit, &mut |_| {});
            inputs[i] = needs.into_iter().collect();
        }
        if inputs == before {
            return inputs;
        }
    }
}

/// The WGSL names of everything at module scope.
struct Names {
    structs: Vec<String>,
    fields: Vec<Vec<String>>,
    globals: Vec<String>,
    functions: Vec<String>,
    /// The name of the generated `@fragment` function.
    wrapper: String,
    /// The private global that counts down the loop budget, and the budget.
    loop_budget: Option<(String, u32)>,
    /// The budget of the loops that hold a barrier. The functions get it by pointer: WGSL
    /// allows a barrier only in uniform control flow, and a private global is never uniform.
    barrier_budget: String,
    /// The functions that reach a barrier, if there is a loop budget.
    barriers: Vec<bool>,
    /// The globals with an input value that each function needs. They are parameters for the
    /// same reason as the budget.
    inputs: Vec<Vec<usize>>,
    /// A private vector with the bits of infinity and NaN. WGSL has no literal for
    /// them, and rejects a const-expression with such a value.
    special_floats: Option<String>,
    /// Every module-scope name, to seed the namers of function scopes.
    module: Rc<Namer>,
}

/// A module with its names.
struct Printer<'m> {
    module: &'m ir::Module,
    names: Names,
}

impl<'m> Printer<'m> {
    fn new(module: &'m ir::Module, loop_limit: Option<u32>) -> Printer<'m> {
        let mut namer = Namer::default();
        let structs: Vec<String> = module.structs.iter().map(|s| namer.name(&s.name)).collect();
        let fields: Vec<Vec<String>> = module
            .structs
            .iter()
            .map(|s| {
                let mut members = Namer::members();
                s.fields.iter().map(|f| members.name(&f.name)).collect()
            })
            .collect();
        let globals = module.globals.iter().map(|g| namer.name(&g.name)).collect();
        let wrapper = match module.functions.get(module.entry) {
            Some(f) => namer.name(&f.name),
            None => namer.name("main"),
        };
        let functions = module
            .functions
            .iter()
            .map(|f| namer.name(&f.name))
            .collect();
        let loop_budget = loop_limit.map(|limit| (namer.name("loop_budget"), limit));
        let mut barriers = vec![false; module.functions.len()];
        while loop_limit.is_some()
            && let Some(i) = (0..barriers.len())
                .find(|&i| !barriers[i] && holds_barrier(&module.functions[i].body, &barriers))
        {
            barriers[i] = true;
        }
        let barrier_budget = match barriers.contains(&true) {
            true => namer.name("barrier_budget"),
            false => String::new(),
        };
        let inputs = inputs(module);
        let mut special = false;
        crate::sema::visit_module(module, &mut |e| {
            special |= matches!(e.kind, ExprKind::Literal(Literal::Float(f)) if !f.is_finite());
        });
        let special_floats = special.then(|| namer.name("special_floats"));
        Printer {
            module,
            names: Names {
                structs,
                fields,
                globals,
                functions,
                wrapper,
                loop_budget,
                barrier_budget,
                barriers,
                inputs,
                special_floats,
                module: Rc::new(namer),
            },
        }
    }

    /// The WGSL spelling of a type.
    fn ty(&self, ty: &Type) -> String {
        ty.wgsl(&|i| self.names.structs[i].clone()).to_string()
    }

    fn print(mut self, options: &PrintOptions<'_>) -> Printed {
        let mut out = String::new();
        let mut subgroups = false;
        for feature in options.features {
            let extension = match feature {
                Feature::PrimitiveIndex => "primitive_index",
                Feature::ClipDistances => "clip_distances",
                Feature::Subgroups if options.target == Target::WebGpu => {
                    subgroups = true;
                    "subgroups"
                }
                _ => continue,
            };
            let _ = writeln!(out, "enable {extension};");
        }
        if options.uniformity == Uniformity::DirectiveOff {
            out.push_str("diagnostic(off, derivative_uniformity);\n");
            if subgroups {
                out.push_str("diagnostic(off, subgroup_uniformity);\n");
            }
        }
        if !out.is_empty() {
            out.push('\n');
        }
        self.print_structs(&mut out);
        self.print_bindings(&mut out);
        self.names.module = Rc::new(self.print_globals(&mut out));
        if let Some((name, _)) = &self.names.loop_budget {
            let _ = writeln!(out, "var<private> {name}: u32;\n");
        }
        if let Some(name) = &self.names.special_floats {
            let _ = writeln!(
                out,
                "var<private> {name}: vec2<u32> = vec2<u32>(0x7f800000u, 0x7fc00000u);\n"
            );
        }
        for f in 0..self.module.functions.len() {
            out.push_str(&Body::function(&self, f));
            out.push('\n');
        }
        let mut printed = Printed::default();
        if self.module.functions.get(self.module.entry).is_some() {
            let (text, inputs, outputs) = entry::wrapper(&self, options);
            out.push_str(&text);
            printed.inputs = inputs;
            printed.outputs = outputs;
        }
        printed.wgsl = out;
        printed.entry_point = self.names.wrapper;
        printed
    }

    fn print_structs(&self, out: &mut String) {
        let used = crate::sema::used_structs(self.module);
        for (i, s) in self.module.structs.iter().enumerate() {
            if !used[i] {
                continue;
            }
            let _ = writeln!(out, "struct {} {{", self.names.structs[i]);
            if s.fields.is_empty() {
                out.push_str("    pad: u32,\n");
            }
            for (f, field) in s.fields.iter().enumerate() {
                let align = field.align.map(|a| format!("@align({a}) "));
                let size = field.size.map(|s| format!("@size({s}) "));
                let _ = writeln!(
                    out,
                    "    {}{}{}: {},",
                    align.unwrap_or_default(),
                    size.unwrap_or_default(),
                    self.names.fields[i][f],
                    self.ty(&field.ty)
                );
            }
            out.push_str("}\n\n");
        }
    }

    fn print_bindings(&self, out: &mut String) {
        let mut any = false;
        for (g, name) in self.module.globals.iter().zip(&self.names.globals) {
            let Some((group, binding)) = g.binding else {
                continue;
            };
            any = true;
            let space = match (g.space, g.ty.resource()) {
                (Space::Uniform, _) => "<uniform>",
                (
                    _,
                    Some(Resource::Buffer {
                        writable: false, ..
                    }),
                ) => "<storage, read>",
                (_, Some(Resource::Buffer { .. }) | None) => "<storage, read_write>",
                _ => "",
            };
            let ty = self.ty(&g.ty);
            let _ = writeln!(
                out,
                "@group({group}) @binding({binding}) var{space} {name}: {ty};"
            );
        }
        if any {
            out.push('\n');
        }
    }

    /// Prints the private and const globals and returns the module names with the
    /// `const` temporaries their values need.
    fn print_globals(&self, out: &mut String) -> Namer {
        let mut body = Body::module_scope(self);
        let mut any = false;
        for (i, g) in self.module.globals.iter().enumerate() {
            let keyword = match g.space {
                Space::Private if g.builtin.is_some() => continue,
                Space::Private => "var<private>",
                Space::Workgroup => "var<workgroup>",
                Space::Const => "const",
                Space::Uniform | Space::Resource => continue,
            };
            any = true;
            let ty = self.ty(&g.ty);
            let init = g.init.as_ref().map(|e| body.top(e));
            for line in body.take_lets() {
                let _ = writeln!(out, "{line}");
            }
            let init = match (init, g.space) {
                (Some(init), _) => format!(" = {init}"),
                (None, Space::Const) => format!(" = {ty}()"),
                (None, _) => String::new(),
            };
            let _ = writeln!(out, "{keyword} {}: {ty}{init};", self.names.globals[i]);
        }
        if any {
            out.push('\n');
        }
        body.into_namer()
    }
}
