//! The generated function with the stage attribute around the entry point.

use std::collections::HashSet;
use std::fmt::Write;

use crate::Stage;
use crate::interface::{Builtin, Leaf, Slot, Tree};
use crate::ir::ParamDir;
use crate::reflection::IoBinding;
use crate::types::{Scalar, Type};

use super::body::Body;
use super::names::Namer;
use super::{PrintOptions, Printer};

/// One member of the input or output struct.
struct Member {
    field: String,
    location: Option<u32>,
    builtin: Option<Builtin>,
    /// The WGSL type of the member.
    ty: String,
    interpolation: Option<&'static str>,
    invariant: bool,
    name: String,
    semantic: String,
}

impl Member {
    fn declaration(&self) -> String {
        let attr = match (self.builtin, self.location) {
            (Some(b), _) if self.invariant => format!("@invariant @builtin({})", b.name()),
            (Some(b), _) => format!("@builtin({})", b.name()),
            (None, l) => format!("@location({})", l.unwrap_or(0)),
        };
        let interpolation = self.interpolation.map(|i| format!(" @interpolate({i})"));
        let interpolation = interpolation.unwrap_or_default();
        format!("{attr}{interpolation} {}: {}", self.field, self.ty)
    }
}

/// The members of one interface struct.
struct Members {
    members: Vec<Member>,
    names: Namer,
}

impl Members {
    fn new() -> Members {
        Members {
            members: Vec::new(),
            names: Namer::members(),
        }
    }

    /// Adds a member of type `ty` for `leaf` and returns its field name. With `body` it is
    /// the name of a parameter there.
    fn add(&mut self, leaf: &Leaf, ty: String, body: Option<&mut Body>) -> String {
        let (builtin, location) = match leaf.slot {
            Slot::Builtin(b) => (Some(b), None),
            Slot::Location(l) => (None, l),
            Slot::ClipDistances(_) => (Some(Builtin::ClipDistances), None),
            Slot::Dropped | Slot::Unused => unreachable!("a value without a slot"),
        };
        if let Some(b) = builtin
            && let Some(member) = self
                .members
                .iter()
                .find(|m| m.builtin.is_some_and(|m| m.name() == b.name()))
        {
            return member.field.clone();
        }
        let field = match body {
            Some(body) => body.fresh(&leaf.name),
            None => self.names.name(&leaf.name),
        };
        self.members.push(Member {
            field: field.clone(),
            location,
            builtin,
            ty,
            interpolation: leaf.interpolation,
            invariant: leaf.invariant,
            name: leaf.name.clone(),
            semantic: leaf.semantic.clone(),
        });
        field
    }

    /// Keeps the first member at each location and gives every other member
    /// the lowest free one that is not in `given`.
    fn assign_locations(&mut self, given: &[u32]) {
        let mut used = HashSet::new();
        for member in &mut self.members {
            if let Some(l) = member.location
                && !used.insert(l)
            {
                member.location = None;
            }
        }
        used.extend(given);
        let mut free = 0;
        for member in &mut self.members {
            if member.location.is_some() || member.builtin.is_some() {
                continue;
            }
            while !used.insert(free) {
                free += 1;
            }
            member.location = Some(free);
        }
    }

    fn declare(&self, out: &mut String, name: &str) {
        let _ = writeln!(out, "struct {name} {{");
        for m in &self.members {
            let _ = writeln!(out, "    {},", m.declaration());
        }
        out.push_str("}\n\n");
    }

    fn reflect(self) -> Vec<IoBinding> {
        let members = self.members.into_iter();
        members
            .map(|m| IoBinding {
                name: m.name,
                semantic: m.semantic,
                location: m.location,
                builtin: m.builtin.map(|b| b.name().to_string()),
                interpolation: m.interpolation.map(str::to_string),
                wgsl_type: m.ty,
            })
            .collect()
    }
}

/// The type that carries a value of type `ty`: a bool as a `u32`.
fn carried(ty: &Type) -> Type {
    match ty.scalar() {
        Some(Scalar::Bool) => ty.with_scalar(Scalar::Uint),
        _ => ty.clone(),
    }
}

/// Builds the interface of the entry point.
struct Wrapper<'p, 'm> {
    p: &'p Printer<'m>,
    body: Body<'p, 'm>,
    inputs: Members,
    outputs: Members,
    input_var: String,
    output_var: String,
    stores: Vec<String>,
    stage: Stage,
}

impl Wrapper<'_, '_> {
    /// A WGSL expression that reads the input `tree` of type `ty`.
    fn input(&mut self, tree: &Tree, ty: &Type) -> String {
        let p = self.p;
        match tree {
            Tree::Leaf(leaf) => self.read(leaf),
            Tree::Parts(parts) => {
                let part = |(i, part): (usize, &Tree)| {
                    let ty = match ty {
                        Type::Struct(s) => p.module.structs[*s].fields[i].ty.clone(),
                        _ => ty.element().expect("an array"),
                    };
                    self.input(part, &ty)
                };
                let parts: Vec<String> = parts.iter().enumerate().map(part).collect();
                format!("{}({})", p.ty(ty), parts.join(", "))
            }
            Tree::Lines(column_major, lines) => {
                let row = ty.element().expect("a matrix");
                let lines: Vec<String> = lines.iter().map(|l| self.input(l, &row)).collect();
                if !column_major {
                    return format!("{}({})", p.ty(ty), lines.join(", "));
                }
                let (count, size) = crate::lower::layout::lines(ty, true);
                if ty.is_wgsl_matrix() {
                    let columns = p.ty(&Type::matrix(count, size));
                    return format!("transpose({columns}({}))", lines.join(", "));
                }
                let rows: Vec<String> = (0..size)
                    .map(|r| {
                        let component = |line: &String| match size {
                            1 => line.clone(),
                            _ => format!("{line}.{}", ["x", "y", "z", "w"][usize::from(r)]),
                        };
                        let lanes: Vec<String> = lines.iter().map(component).collect();
                        match lanes.as_slice() {
                            [lane] => lane.clone(),
                            lanes => format!("{}({})", p.ty(&row), lanes.join(", ")),
                        }
                    })
                    .collect();
                format!("{}({})", p.ty(ty), rows.join(", "))
            }
        }
    }

    /// Adds an input and returns the WGSL that reads it.
    fn add_input(&mut self, leaf: &Leaf, ty: String) -> String {
        // The uniformity rules of WGSL see a struct as one value, so an id of the invocation
        // would make the id of the workgroup non-uniform.
        if self.stage == Stage::Compute {
            return self.inputs.add(leaf, ty, Some(&mut self.body));
        }
        let field = self.inputs.add(leaf, ty, None);
        format!("{}.{field}", self.input_var)
    }

    /// Reads one scalar or vector.
    fn read(&mut self, leaf: &Leaf) -> String {
        let p = self.p;
        let ty = &leaf.ty;
        if leaf.slot == Slot::Unused {
            return format!("{}()", p.ty(ty));
        }
        let Slot::Builtin(builtin) = leaf.slot else {
            let stored = p.ty(&carried(ty));
            let read = self.add_input(leaf, stored.clone());
            return match ty {
                Type::Scalar(Scalar::Bool) => format!("({read} != 0u)"),
                Type::Vector(Scalar::Bool, _) => format!("({read} != {stored}(0u))"),
                _ => read,
            };
        };
        let read = self.add_input(leaf, p.ty(&builtin.ty()));
        let size = ty.size().unwrap_or(1);
        let given = builtin.ty();
        let mut text = match size {
            _ if given.size() == Some(size) => read.clone(),
            n => format!("{read}.{}", &"xyzw"[..usize::from(n)]),
        };
        match builtin {
            // WGSL gives the reciprocal of the `w` of Direct3D.
            Builtin::Position if size == 4 => {
                text = format!("vec4<f32>({read}.xyz, 1.0f / {read}.w)");
            }
            // Direct3D 9 has pixel centres at whole numbers.
            Builtin::PixelIndex => {
                text = match size {
                    1 => format!("({text} - 0.5f)"),
                    n => format!("({text} - vec{n}<f32>(0.5f))"),
                }
            }
            Builtin::FaceSign if ty.scalar() != Some(Scalar::Bool) => {
                return format!("{}(select(-1.0f, 1.0f, {read}))", p.ty(ty));
            }
            _ => {}
        }
        if given.scalar() == ty.scalar() {
            return text;
        }
        format!("{}({text})", p.ty(ty))
    }

    /// Stores `value`, of type `ty`, into the outputs.
    fn output(&mut self, tree: &Tree, ty: &Type, value: &str) {
        let p = self.p;
        match tree {
            Tree::Leaf(leaf) => self.store(leaf, value),
            Tree::Parts(parts) => {
                for (i, part) in parts.iter().enumerate() {
                    match ty {
                        Type::Struct(s) => {
                            let read = format!("{value}.{}", p.names.fields[*s][i]);
                            self.output(part, &p.module.structs[*s].fields[i].ty, &read);
                        }
                        _ => {
                            let element = ty.element().expect("an array");
                            self.output(part, &element, &format!("{value}[{i}]"));
                        }
                    }
                }
            }
            Tree::Lines(column_major, lines) => {
                let (count, size) = crate::lower::layout::lines(ty, *column_major);
                let scalar = ty.scalar().unwrap_or(Scalar::Float);
                let line = Type::vector(scalar, size);
                for (tree, i) in lines.iter().zip(0..count) {
                    let read = if !column_major {
                        format!("{value}[{i}]")
                    } else {
                        let lane = |r: u8| match count {
                            1 => format!("{value}[{r}]"),
                            _ => format!("{value}[{r}][{i}]"),
                        };
                        let lanes: Vec<String> = (0..size).map(lane).collect();
                        match lanes.as_slice() {
                            [lane] => lane.clone(),
                            lanes => format!("{}({})", p.ty(&line), lanes.join(", ")),
                        }
                    };
                    self.output(tree, &line, &read);
                }
            }
        }
    }

    /// Stores one scalar or vector.
    fn store(&mut self, leaf: &Leaf, value: &str) {
        let ty = &leaf.ty;
        let (given, value) = match leaf.slot {
            Slot::Dropped => return,
            Slot::Unused => unreachable!("an output"),
            Slot::ClipDistances(first) => {
                let size = ty.size().unwrap_or(1);
                let count = first + size;
                let field = self.outputs.add(leaf, String::new(), None);
                let member = self.outputs.members.iter_mut().find(|m| m.field == field);
                member.expect("the added member").ty = format!("array<f32, {count}>");
                for i in 0..size {
                    let lane = match size {
                        1 => value.to_string(),
                        _ => format!("{value}.{}", ["x", "y", "z", "w"][usize::from(i)]),
                    };
                    let element = format!("{}.{field}[{}]", self.output_var, first + i);
                    self.stores.push(format!("{element} = {lane};"));
                }
                return;
            }
            Slot::Builtin(builtin) => {
                let given = builtin.ty();
                let value = match (&given, ty) {
                    (Type::Scalar(_), Type::Vector(..)) => format!("{value}.x"),
                    _ => value.to_string(),
                };
                (given, value)
            }
            Slot::Location(_) => (carried(ty), value.to_string()),
        };
        let mut stored = self.p.ty(&given);
        let mut value = match given.scalar() == ty.scalar() {
            true => value,
            false => format!("{stored}({value})"),
        };
        // WebGPU needs a value for every channel of a color target. Direct3D leaves the
        // others undefined.
        let size = given.size().unwrap_or(4);
        if self.stage == Stage::Fragment && matches!(leaf.slot, Slot::Location(_)) && size < 4 {
            let scalar = given.scalar().unwrap_or(Scalar::Float);
            let rest: &str = match scalar {
                Scalar::Float => "0.0f, 0.0f, 1.0f",
                Scalar::Int => "0i, 0i, 1i",
                _ => "0u, 0u, 1u",
            };
            stored = self.p.ty(&Type::Vector(scalar, 4));
            let rest: Vec<&str> = rest.split(", ").skip(usize::from(size) - 1).collect();
            value = format!("{stored}({value}, {})", rest.join(", "));
        }
        let field = self.outputs.add(leaf, stored, None);
        self.stores
            .push(format!("{}.{field} = {value};", self.output_var));
    }
}

/// Prints the wrapper of the entry point with its interface.
pub(super) fn wrapper(
    p: &Printer<'_>,
    options: &PrintOptions<'_>,
) -> (String, Vec<IoBinding>, Vec<IoBinding>) {
    let stage = options.stage;
    let module = p.module;
    let func = &module.functions[module.entry];
    let (kind, attribute) = match stage {
        Stage::Vertex => ("Vertex", "@vertex".to_string()),
        Stage::Fragment => ("Fragment", "@fragment".to_string()),
        Stage::Compute => {
            let [x, y, z] = module.workgroup_size.unwrap_or([1; 3]);
            let attribute = format!("@compute @workgroup_size({x}, {y}, {z})");
            ("Compute", attribute)
        }
    };
    let mut body = Body::detached(p);
    let input_struct = body.fresh(&format!("{kind}Input"));
    let output_struct = body.fresh(&format!("{kind}Output"));
    let input_var = body.fresh("input");
    let output_var = body.fresh("output");
    let mut w = Wrapper {
        p,
        body,
        inputs: Members::new(),
        outputs: Members::new(),
        input_var,
        output_var,
        stores: Vec::new(),
        stage,
    };
    let mut lines = Vec::new();
    let mut params = Vec::new();
    for (global, name) in module.globals.iter().zip(&p.names.globals) {
        if let Some(builtin) = global.builtin {
            if builtin == Builtin::SubgroupInvocationId && options.counts_lanes(module) {
                lines.push(format!("let {name} = subgroupExclusiveAdd(1u);"));
                continue;
            }
            // naga's HLSL output is wrong for a subgroup value in a struct.
            let ty = p.ty(&builtin.ty());
            params.push(format!("@builtin({}) {name}: {ty}", builtin.name()));
        }
    }
    for g in crate::sema::entry_init_order(module) {
        if let Some(init) = &module.globals[g].entry_init {
            let value = w.body.top(init);
            lines.extend(w.body.take_lets());
            lines.push(format!("{} = {value};", p.names.globals[g]));
        }
    }
    let mut args = Vec::new();
    let mut after = Vec::new();
    for (param, (input, output)) in func.params.iter().zip(&module.interface.params) {
        let local = &func.locals[param.local];
        let value = input.as_ref().map(|tree| w.input(tree, &local.ty));
        if param.dir == ParamDir::In {
            args.extend(value);
            continue;
        }
        let var = w.body.fresh(&local.name);
        let ty = p.ty(&local.ty);
        let init = value.map(|v| format!(" = {v}")).unwrap_or_default();
        lines.push(format!("var {var}: {ty}{init};"));
        args.push(format!("&{var}"));
        if let Some(tree) = output {
            after.push((tree, &local.ty, var));
        }
    }
    let inputs = p.names.inputs[module.entry].iter();
    args.extend(inputs.map(|&g| p.names.globals[g].clone()));
    if let (true, Some((_, limit))) = (p.names.barriers[module.entry], &p.names.loop_budget) {
        let name = &p.names.barrier_budget;
        lines.push(format!("var {name} = {limit}u;"));
        args.push(format!("&{name}"));
    }
    let call = format!("{}({})", p.names.functions[module.entry], args.join(", "));
    if let Some(tree) = &module.interface.ret {
        let result = w.body.fresh("result");
        lines.push(format!("let {result} = {call};"));
        w.output(tree, &func.ret, &result);
    } else {
        lines.push(format!("{call};"));
    }
    for (tree, ty, var) in after {
        w.output(tree, ty, &var);
    }
    // Vertex attributes and color targets have locations of their own.
    let varying = |is: bool| {
        if is {
            module.interface.given.as_slice()
        } else {
            &[]
        }
    };
    w.inputs.assign_locations(varying(stage == Stage::Fragment));
    w.outputs.assign_locations(varying(stage == Stage::Vertex));
    let mut out = String::new();
    let has_outputs = !w.outputs.members.is_empty();
    if stage == Stage::Compute {
        params.splice(0..0, w.inputs.members.iter().map(Member::declaration));
    } else if !w.inputs.members.is_empty() {
        w.inputs.declare(&mut out, &input_struct);
        params.insert(0, format!("{}: {input_struct}", w.input_var));
    }
    if has_outputs {
        w.outputs.declare(&mut out, &output_struct);
    }
    let params = params.join(", ");
    let ret = if has_outputs {
        format!(" -> {output_struct}")
    } else {
        String::new()
    };
    let _ = writeln!(out, "{attribute}\nfn {}({params}){ret} {{", p.names.wrapper);
    if let Some((name, limit)) = &p.names.loop_budget {
        let _ = writeln!(out, "    {name} = {limit}u;");
    }
    for line in &lines {
        let _ = writeln!(out, "    {line}");
    }
    if has_outputs {
        let _ = writeln!(out, "    var {}: {output_struct};", w.output_var);
        for store in &w.stores {
            let _ = writeln!(out, "    {store}");
        }
        let _ = writeln!(out, "    return {};", w.output_var);
    }
    out.push_str("}\n");
    (out, w.inputs.reflect(), w.outputs.reflect())
}
