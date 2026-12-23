//! The HLSL text of a program, and the case that runs it.

use std::fmt::{self, Write};

use crate::case::{Address, Case, Dialect, Input, Sampler, Scalar, Texture, Uniform};
use crate::tree::{
    Base, Binary, COORDINATE, Expr, Function, Id, Kind, Loop, Mode, Op, Program, SIDE, Shape, Stmt,
    Style, Target, Type, Var, common,
};

const COMMA: u8 = 0;
const ASSIGN: u8 = 1;
const SELECT: u8 = 2;
const UNARY: u8 = 13;
const POSTFIX: u8 = 14;
const PRIMARY: u8 = 15;

/// The text and the precedence.
fn operator(op: Binary) -> (&'static str, u8) {
    match op {
        Binary::Or => ("||", 3),
        Binary::And => ("&&", 4),
        Binary::BitOr => ("|", 5),
        Binary::BitXor => ("^", 6),
        Binary::BitAnd => ("&", 7),
        Binary::Equal => ("==", 8),
        Binary::NotEqual => ("!=", 8),
        Binary::Less => ("<", 9),
        Binary::LessEqual => ("<=", 9),
        Binary::Greater => (">", 9),
        Binary::GreaterEqual => (">=", 9),
        Binary::Shl => ("<<", 10),
        Binary::Shr => (">>", 10),
        Binary::Add => ("+", 11),
        Binary::Sub => ("-", 11),
        Binary::Mul => ("*", 12),
        Binary::Div => ("/", 12),
        Binary::Mod => ("%", 12),
    }
}

fn number(base: Base, value: f64) -> String {
    match base {
        Base::Float => format!("{:?}", value as f32),
        // The minus sign is an operator in HLSL.
        Base::Int if value == f64::from(i32::MIN) => "(-2147483647 - 1)".to_string(),
        Base::Int => format!("{value}"),
        Base::Uint => format!("{value}u"),
        Base::Bool => (value != 0.0).to_string(),
    }
}

/// The type name, and the array sizes that follow the variable name.
fn type_name(ty: &Type) -> (String, String) {
    match ty {
        Type::Num(base, shape) => {
            let base = match base {
                Base::Bool => "bool",
                Base::Int => "int",
                Base::Uint => "uint",
                Base::Float => "float",
            };
            let name = match shape {
                Shape::Scalar => base.to_string(),
                Shape::Vector(n) => format!("{base}{n}"),
                Shape::Matrix(rows, columns) => format!("{base}{rows}x{columns}"),
            };
            (name, String::new())
        }
        Type::Struct(s) => (format!("S{s}"), String::new()),
        Type::Array(ty, n) => {
            let (name, sizes) = type_name(ty);
            (name, format!("[{n}]{sizes}"))
        }
        Type::Sampler => ("sampler2D".to_string(), String::new()),
    }
}

/// True for a matrix or an array of them.
fn is_matrix(ty: &Type) -> bool {
    match ty {
        Type::Array(ty, _) => is_matrix(ty),
        _ => matches!(ty, Type::Num(_, Shape::Matrix(..))),
    }
}

fn field_name(i: usize) -> char {
    (b'a' + i as u8) as char
}

struct Printer<'a> {
    program: &'a Program,
    vars: Vec<String>,
    functions: Vec<bool>,
    used: Vec<bool>,
    out: String,
}

/// A letter for the kind of each variable, and a number among the used ones.
fn names(program: &Program, used: &[bool]) -> Vec<String> {
    let mut counts = [0; 128];
    let name = |(var, used): (&Var, &bool)| {
        let letter = match var.kind {
            Kind::Uniform(_) => 'k',
            Kind::Static(_) => 'g',
            Kind::Constant(_) => 'C',
            Kind::Macro(_) => 'M',
            Kind::Texture(_) => 't',
            Kind::Param(..) => 'v',
            Kind::Local => 'x',
            Kind::Counter => 'i',
            Kind::Position => return "pos".to_string(),
            Kind::Coordinate => return "p".to_string(),
            Kind::This => return "this".to_string(),
        };
        let count = &mut counts[letter as usize];
        // An unused parameter or counter still prints.
        if *used || matches!(var.kind, Kind::Param(..) | Kind::Counter) {
            *count += 1;
        }
        format!("{letter}{}", *count)
    };
    program.vars.iter().zip(used).map(name).collect()
}

/// The HLSL of everything that `main` reaches.
pub fn hlsl(program: &Program) -> String {
    let (functions, used) = program.used();
    let mut printer = Printer {
        program,
        vars: names(program, &used),
        functions,
        used: used.clone(),
        out: String::new(),
    };
    printer
        .print(&used)
        .expect("a String takes every character");
    printer.out
}

impl Printer<'_> {
    fn declaration(&self, id: Id) -> String {
        let (name, sizes) = type_name(&self.program.vars[id].ty);
        format!("{name} {}{sizes}", self.vars[id])
    }

    fn print(&mut self, used: &[bool]) -> fmt::Result {
        let program = self.program;
        let mut structs = vec![false; program.structs.len()];
        program.visit(&mut |e| mark(&e.ty, program, &mut structs));
        for (var, used) in program.vars.iter().zip(used) {
            if *used {
                mark(&var.ty, program, &mut structs);
            }
        }
        for (s, fields) in program.structs.iter().enumerate() {
            if !structs[s] {
                continue;
            }
            writeln!(self.out, "struct S{s} {{")?;
            for (i, ty) in fields.iter().enumerate() {
                let (name, sizes) = type_name(ty);
                writeln!(self.out, "    {name} {}{sizes};", field_name(i))?;
            }
            for i in 0..program.functions.len() {
                if program.functions[i].owner == Some(s) && self.functions[i] {
                    self.function(&program.functions[i])?;
                }
            }
            writeln!(self.out, "}};")?;
        }
        let block = program.target != Target::D3d9;
        let of_kind = |test: fn(&Kind) -> bool| {
            (0..program.vars.len()).filter(move |&i| used[i] && test(&program.vars[i].kind))
        };
        let uniforms: Vec<Id> = of_kind(|k| matches!(k, Kind::Uniform(_))).collect();
        if block && !uniforms.is_empty() {
            writeln!(self.out, "cbuffer Constants {{")?;
        }
        for &id in &uniforms {
            let mut line = self.declaration(id);
            if id % 3 == 0 && is_matrix(&program.vars[id].ty) {
                line = format!("row_major {line}");
            }
            writeln!(self.out, "{}{line};", if block { "    " } else { "" })?;
        }
        if block && !uniforms.is_empty() {
            writeln!(self.out, "}};")?;
        }
        let inner: Vec<Id> = program
            .functions
            .iter()
            .flat_map(|f| &f.statics)
            .copied()
            .collect();
        for id in of_kind(|k| !matches!(k, Kind::Uniform(_))) {
            if inner.contains(&id) {
                continue;
            }
            let var = &program.vars[id];
            let line = self.declaration(id);
            let (word, value) = match &var.kind {
                Kind::Texture(_) => {
                    writeln!(self.out, "{line};")?;
                    continue;
                }
                Kind::Macro(value) => {
                    let value = number(var.ty.base(), *value);
                    writeln!(self.out, "#define {} {value}", self.vars[id])?;
                    continue;
                }
                Kind::Static(values) => ("static", self.values(&var.ty, values)),
                Kind::Constant(e) => {
                    let value = match &e.op {
                        Op::Literal(values) => self.values(&var.ty, values),
                        _ => self.expr(e, 0),
                    };
                    ("static const", value)
                }
                _ => continue,
            };
            writeln!(self.out, "{word} {line} = {value};")?;
        }
        for (i, function) in program.functions.iter().enumerate() {
            if self.functions[i] && function.owner.is_none() {
                self.function(function)?;
            }
        }
        Ok(())
    }

    /// Values as a constructor, or as a list in braces.
    fn values(&self, ty: &Type, values: &[f64]) -> String {
        let (base, shape) = match ty {
            Type::Num(base, shape) => (*base, *shape),
            _ => {
                let bases = self.program.bases(ty);
                let list = bases.iter().zip(values).map(|(b, v)| number(*b, *v));
                return format!("{{ {} }}", list.collect::<Vec<_>>().join(", "));
            }
        };
        let list: Vec<String> = values.iter().map(|v| number(base, *v)).collect();
        match shape {
            Shape::Scalar => list[0].clone(),
            _ => format!("{}({})", type_name(ty).0, list.join(", ")),
        }
    }

    fn function(&mut self, function: &Function) -> fmt::Result {
        let program = self.program;
        if std::ptr::eq(function, program.main()) {
            self.entry()?;
        } else {
            let result = function
                .result
                .as_ref()
                .map_or("void".to_string(), |ty| type_name(ty).0);
            let skip = usize::from(function.owner.is_some());
            let params = function.params[skip..].iter().map(|&id| {
                let mode = match program.vars[id].kind {
                    Kind::Param(Mode::Out, _) => "out ",
                    Kind::Param(Mode::InOut, _) => "inout ",
                    _ => "",
                };
                let mut text = format!("{mode}{}", self.declaration(id));
                if let Kind::Param(_, Some(value)) = &program.vars[id].kind {
                    text += &format!(" = {}", self.values(&program.vars[id].ty, value));
                }
                text
            });
            let params = params.collect::<Vec<_>>().join(", ");
            writeln!(self.out, "{result} f{}({params}) {{", function.name)?;
        }
        for &id in &function.statics {
            let var = &program.vars[id];
            if let Kind::Static(values) = &var.kind
                && self.used[id]
            {
                let (line, value) = (self.declaration(id), self.values(&var.ty, values));
                writeln!(self.out, "    static {line} = {value};")?;
            }
        }
        self.block(&function.body, 1)?;
        writeln!(self.out, "}}")
    }

    /// The first lines of the entry point, with every input.
    fn entry(&mut self) -> fmt::Result {
        self.out += match self.program.target {
            Target::D3d9 => "float4 main(float4 p : TEXCOORD0) : COLOR0 {\n",
            Target::Hlsl2018 | Target::Hlsl2021 => {
                "float4 main(float4 pos : SV_Position, float4 p : TEXCOORD0) : SV_Target {\n"
            }
            Target::Compute => {
                "RWStructuredBuffer<float4> result;
[numthreads(8, 8, 1)]
void main(uint3 id : SV_DispatchThreadID) {
    float4 pos = float4(id.xy + 0.5, 0.5, 1.0);
    float4 p = float4(pos.xy, pos.x - 4.0, 2.0 - pos.y * 0.5);
"
            }
        };
        Ok(())
    }

    fn block(&mut self, block: &[Stmt], depth: usize) -> fmt::Result {
        block.iter().try_for_each(|s| self.stmt(s, depth))
    }

    fn stmt(&mut self, stmt: &Stmt, depth: usize) -> fmt::Result {
        let pad = "    ".repeat(depth);
        match stmt {
            Stmt::Declare(id, value) => {
                let line = self.declaration(*id);
                let value = value.as_ref().map_or(String::new(), |e| {
                    let list = !matches!(e.ty, Type::Num(..));
                    match &e.op {
                        Op::Literal(values) if list => {
                            format!(" = {}", self.values(&e.ty, values))
                        }
                        _ => format!(" = {}", self.converted(e)),
                    }
                });
                writeln!(self.out, "{pad}{line}{value};")
            }
            Stmt::Expr(e) => writeln!(self.out, "{pad}{};", self.expr(e, COMMA)),
            Stmt::If(c, yes, no) => {
                writeln!(self.out, "{pad}if ({}) {{", self.condition(c, COMMA))?;
                self.block(yes, depth + 1)?;
                if !no.is_empty() {
                    writeln!(self.out, "{pad}}} else {{")?;
                    self.block(no, depth + 1)?;
                }
                writeln!(self.out, "{pad}}}")
            }
            Stmt::Switch(value, choices) => {
                writeln!(self.out, "{pad}switch ({}) {{", self.expr(value, COMMA))?;
                for choice in choices {
                    for label in &choice.labels {
                        match label {
                            Some(n) => writeln!(self.out, "{pad}case {n}:")?,
                            None => writeln!(self.out, "{pad}default:")?,
                        }
                    }
                    writeln!(self.out, "{pad}{{")?;
                    self.block(&choice.body, depth + 1)?;
                    if !choice.body.last().is_some_and(Stmt::jumps) {
                        writeln!(self.out, "{pad}    break;")?;
                    }
                    writeln!(self.out, "{pad}}}")?;
                }
                writeln!(self.out, "{pad}}}")
            }
            Stmt::Loop(l) => self.repeat(l, &pad, depth),
            Stmt::Break => writeln!(self.out, "{pad}break;"),
            Stmt::Continue => writeln!(self.out, "{pad}continue;"),
            Stmt::Discard => writeln!(self.out, "{pad}discard;"),
            Stmt::Return(value) => match value {
                Some(e) if self.program.target == Target::Compute && self.in_main(e) => {
                    let value = self.converted(e);
                    writeln!(
                        self.out,
                        "{pad}result[id.y * 8 + id.x] = {value};\n{pad}return;"
                    )
                }
                Some(e) => writeln!(self.out, "{pad}return {};", self.converted(e)),
                None => writeln!(self.out, "{pad}return;"),
            },
        }
    }

    /// True for the value of a `return` in `main`.
    fn in_main(&self, value: &Expr) -> bool {
        let mut found = false;
        crate::tree::visit(&self.program.main().body, &mut |s| {
            found |= s.expr().is_some_and(|e| std::ptr::eq(e, value));
        });
        found
    }

    fn repeat(&mut self, l: &Loop, pad: &str, depth: usize) -> fmt::Result {
        let (i, n) = (self.vars[l.counter].clone(), l.count);
        // The parentheses keep the bound of the loop.
        let also = l.also.as_ref();
        let also = also.map_or(String::new(), |e| {
            format!(" && ({})", self.condition(e, COMMA))
        });
        match l.style {
            Style::For => {
                writeln!(
                    self.out,
                    "{pad}for (int {i} = 0; {i} < {n}{also}; {i}++) {{"
                )?;
            }
            Style::ForDown => {
                let last = n.saturating_sub(1);
                writeln!(
                    self.out,
                    "{pad}for (int {i} = {last}; {i} >= 0{also}; --{i}) {{"
                )?;
            }
            Style::While => {
                writeln!(
                    self.out,
                    "{pad}int {i} = -1;\n{pad}while (++{i} < {n}{also}) {{"
                )?;
            }
            Style::DoWhile => {
                writeln!(self.out, "{pad}int {i} = -1;\n{pad}do {{\n{pad}    {i}++;")?;
            }
        }
        self.block(&l.body, depth + 1)?;
        match l.style {
            Style::DoWhile => writeln!(self.out, "{pad}}} while ({i} < {}{also});", n - 1),
            _ => writeln!(self.out, "{pad}}}"),
        }
    }

    /// An expression where HLSL converts to the type that the tree has.
    fn converted(&self, e: &Expr) -> String {
        self.expr(e.strip(), ASSIGN)
    }

    /// A condition; HLSL converts it to bool.
    fn condition(&self, e: &Expr, min: u8) -> String {
        let inner = e.strip();
        let shape = |e: &Expr| e.ty.num().map(|n| n.1);
        let e = if shape(inner) == shape(e) { inner } else { e };
        self.expr(e, min)
    }

    fn list(&self, args: &[Expr], text: impl Fn(&Expr) -> String) -> String {
        args.iter().map(text).collect::<Vec<_>>().join(", ")
    }

    /// Two operands that HLSL converts to a common type. An implicit conversion that
    /// the common type does not give becomes a cast.
    fn operands<'e>(&self, a: &'e Expr, b: &'e Expr) -> (&'e Expr, &'e Expr) {
        let gives = |x: &Expr, y: &Expr| common(&x.ty, &y.ty).as_ref() == Some(&a.ty);
        let (x, y) = (a.strip(), b.strip());
        if gives(x, y) {
            (x, y)
        } else if gives(x, b) {
            (x, b)
        } else if gives(a, y) {
            (a, y)
        } else {
            (a, b)
        }
    }

    /// The text of `e`, in parentheses when it binds weaker than `min`.
    fn expr(&self, e: &Expr, min: u8) -> String {
        let arg = |i: usize, min: u8| self.expr(&e.args[i], min);
        let (text, level) = match &e.op {
            Op::Literal(values) => match e.ty {
                Type::Num(_, Shape::Scalar) if values[0] < 0.0 || values[0].is_sign_negative() => {
                    (self.values(&e.ty, values), UNARY)
                }
                Type::Num(..) => (self.values(&e.ty, values), PRIMARY),
                // The only value of a struct or an array outside a declaration.
                _ => {
                    let (name, sizes) = type_name(&e.ty);
                    (format!("({name}{sizes})0"), UNARY)
                }
            },
            Op::Var(id) => (self.vars[*id].clone(), PRIMARY),
            Op::Field(i) => {
                let object = &e.args[0];
                let hidden = matches!(object.op, Op::Var(id) if self.vars[id] == "this");
                let name = field_name(*i);
                if hidden && !e.id.is_multiple_of(4) {
                    (name.to_string(), PRIMARY)
                } else {
                    (format!("{}.{name}", arg(0, POSTFIX)), POSTFIX)
                }
            }
            Op::Index => (format!("{}[{}]", arg(0, POSTFIX), arg(1, COMMA)), POSTFIX),
            Op::Swizzle(parts) => {
                let matrix = matches!(e.args[0].ty, Type::Num(_, Shape::Matrix(..)));
                let parts: String = parts
                    .iter()
                    .map(|&c| match (matrix, e.id % 2) {
                        (false, _) => ["x", "y", "z", "w"][c].to_string(),
                        (true, 0) => format!("_m{}{}", c / 4, c % 4),
                        (true, _) => format!("_{}{}", c / 4 + 1, c % 4 + 1),
                    })
                    .collect();
                (format!("{}.{parts}", arg(0, POSTFIX)), POSTFIX)
            }
            Op::Neg => (format!("-{}", arg(0, UNARY + 1)), UNARY),
            Op::Not => (format!("!{}", arg(0, UNARY)), UNARY),
            Op::BitNot => (format!("~{}", arg(0, UNARY)), UNARY),
            Op::Step { add, prefix } => {
                let step = if *add { "++" } else { "--" };
                if *prefix {
                    (format!("{step}{}", arg(0, UNARY)), UNARY)
                } else {
                    (format!("{}{step}", arg(0, POSTFIX)), POSTFIX)
                }
            }
            Op::Binary(op) => {
                let (text, level) = operator(*op);
                let (a, b) = if op.is_logic() {
                    let [a, b] = [0, 1].map(|i| &e.args[i]);
                    (self.condition(a, level), self.condition(b, level + 1))
                } else {
                    let (a, b) = self.operands(&e.args[0], &e.args[1]);
                    (self.expr(a, level), self.expr(b, level + 1))
                };
                (format!("{a} {text} {b}"), level)
            }
            Op::Assign(op) => {
                let op = op.map_or("", |op| operator(op).0);
                // A compound assignment works in the common type of both sides.
                let value = match op {
                    "" => self.converted(&e.args[1]),
                    _ => arg(1, ASSIGN),
                };
                (format!("{} {op}= {value}", arg(0, UNARY)), ASSIGN)
            }
            Op::Select => {
                let (a, b) = self.operands(&e.args[1], &e.args[2]);
                let condition = self.condition(&e.args[0], SELECT + 1);
                let (a, b) = (self.expr(a, ASSIGN), self.expr(b, SELECT));
                (format!("{condition} ? {a} : {b}"), SELECT)
            }
            Op::Convert { .. } => {
                let (name, sizes) = type_name(&e.ty);
                let scalar = matches!(e.ty, Type::Num(_, Shape::Scalar))
                    && matches!(e.args[0].ty, Type::Num(_, Shape::Scalar));
                if scalar && e.id.is_multiple_of(2) {
                    (format!("{name}({})", arg(0, ASSIGN)), PRIMARY)
                } else {
                    (format!("({name}{sizes}){}", arg(0, UNARY)), UNARY)
                }
            }
            Op::Construct => match e.ty {
                Type::Num(..) => {
                    // A constructor converts the base of its arguments, not their size.
                    let args = self.list(&e.args, |a| {
                        let inner = a.strip();
                        let same = inner.ty.num().map(|n| n.1) == a.ty.num().map(|n| n.1);
                        self.expr(if same { inner } else { a }, ASSIGN)
                    });
                    (format!("{}({args})", type_name(&e.ty).0), PRIMARY)
                }
                _ => {
                    let args = self.list(&e.args, |a| match &a.op {
                        Op::Literal(values) => self.values(&a.ty, values),
                        _ => self.expr(a, ASSIGN),
                    });
                    (format!("{{ {args} }}"), PRIMARY)
                }
            },
            Op::Intrinsic(name) => {
                // A scalar fits every size when another argument has the full type.
                let splats = ["min", "max", "clamp", "lerp", "step", "smoothstep"];
                let full = |i: usize| {
                    let others = e.args.iter().enumerate().filter(|(j, _)| *j != i);
                    let ty = &e.args[i].ty;
                    others.into_iter().any(|(_, b)| b.strip().ty == *ty)
                };
                let args = e.args.iter().enumerate().map(|(i, a)| {
                    let scalar = a.strip().ty.num() == a.ty.num().map(|n| (n.0, Shape::Scalar));
                    let splat = scalar && full(i) && splats.contains(name);
                    let a = if splat { a.strip() } else { a };
                    self.expr(a, ASSIGN)
                });
                let args = args.collect::<Vec<_>>().join(", ");
                (format!("{name}({args})"), PRIMARY)
            }
            Op::Call(f) => {
                let function = &self.program.functions[*f];
                let same = |g: &&Function| g.name == function.name && g.owner == function.owner;
                let overloaded = self.program.functions.iter().filter(same).count() > 1;
                let skip = usize::from(function.owner.is_some());
                let args = self.list(&e.args[skip..], |a| match (overloaded, &a.op) {
                    // A plain number fits int, uint and float.
                    (true, Op::Literal(_)) => {
                        format!("({}){}", type_name(&a.ty).0, self.expr(a, UNARY))
                    }
                    (true, _) => self.expr(a, ASSIGN),
                    (false, _) => self.converted(a),
                });
                let call = format!("f{}({args})", function.name);
                match function.owner {
                    Some(_) => (format!("{}.{call}", arg(0, POSTFIX)), POSTFIX),
                    None => (call, PRIMARY),
                }
            }
            Op::Comma => (format!("{}, {}", arg(0, ASSIGN), arg(1, ASSIGN)), COMMA),
        };
        if level < min {
            format!("({text})")
        } else {
            text
        }
    }
}

/// Marks the structs in a type.
fn mark(ty: &Type, program: &Program, structs: &mut [bool]) {
    match ty {
        Type::Struct(s) => {
            structs[*s] = true;
            for field in &program.structs[*s] {
                mark(field, program, structs);
            }
        }
        Type::Array(ty, _) => mark(ty, program, structs),
        _ => {}
    }
}

/// The word of a value in a uniform.
fn word(base: Base, value: f64) -> u32 {
    match base {
        Base::Float => (value as f32).to_bits(),
        Base::Int => (value as i32).cast_unsigned(),
        Base::Uint => value as u32,
        Base::Bool => u32::from(value != 0.0),
    }
}

/// Adds one uniform for each leaf of a type.
fn uniforms(program: &Program, ty: &Type, path: &str, values: &[f64], out: &mut Vec<Uniform>) {
    let nested = |ty: &Type| matches!(ty, Type::Struct(_) | Type::Array(..));
    match ty {
        Type::Struct(s) => {
            let mut at = 0;
            for (i, field) in program.structs[*s].iter().enumerate() {
                let size = program.size(field);
                let path = format!("{path}.{}", field_name(i));
                uniforms(program, field, &path, &values[at..at + size], out);
                at += size;
            }
        }
        Type::Array(element, n) if nested(element) => {
            let size = program.size(element);
            for i in 0..*n {
                let path = format!("{path}[{i}]");
                uniforms(
                    program,
                    element,
                    &path,
                    &values[i * size..(i + 1) * size],
                    out,
                );
            }
        }
        _ => {
            let base = program.bases(ty)[0];
            out.push(Uniform {
                name: path.to_string(),
                scalar: match base {
                    Base::Float => Scalar::F32,
                    Base::Int => Scalar::I32,
                    Base::Uint => Scalar::U32,
                    Base::Bool => Scalar::Bool,
                },
                words: values.iter().map(|v| word(base, *v)).collect(),
            });
        }
    }
}

/// The case that runs a program on the compilers of its target.
pub fn case(program: &Program, name: &str) -> Case {
    let text = hlsl(program);
    let mut case = match program.target {
        Target::D3d9 => Case::pixel(name, &text, Dialect::D3d9, SIDE, SIDE),
        Target::Hlsl2018 | Target::Hlsl2021 => {
            Case::pixel(name, &text, Dialect::Modern, SIDE, SIDE)
        }
        Target::Compute => Case::compute(name, &text, [1, 1, 1]).output(
            "result",
            &[Scalar::F32; 4],
            vec![0; (SIDE * SIDE * 4) as usize],
        ),
    };
    if matches!(program.target, Target::Hlsl2018 | Target::Compute) {
        case.hlsl_version = "2018".to_string();
    }
    case.references = program.target.references().to_vec();
    case.tolerance = program.tolerance;
    if program.target != Target::Compute {
        case.inputs.push(Input {
            semantic: "TEXCOORD0".to_string(),
            value: COORDINATE,
        });
    }
    let used = program.used().1;
    let names = names(program, &used);
    for ((var, name), _) in program.vars.iter().zip(names).zip(used).filter(|v| v.1) {
        match &var.kind {
            Kind::Uniform(values) => {
                uniforms(program, &var.ty, &name, values, &mut case.uniforms);
            }
            Kind::Texture(texture) => case.textures.push(Texture {
                name,
                ..texture.clone()
            }),
            _ => {}
        }
    }
    case.samplers = case
        .textures
        .iter()
        .map(|t| Sampler {
            name: t.name.clone(),
            linear: false,
            address: Address::Wrap,
            compare: None,
        })
        .collect();
    case
}
