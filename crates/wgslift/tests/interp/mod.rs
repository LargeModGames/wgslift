//! Runs translated WGSL on the CPU, over naga's IR, so that a test can compare
//! results and not text. One invocation, no textures.

use std::collections::HashMap;

use naga::{
    AddressSpace, BinaryOperator as B, Block, Expression as E, Function, GlobalVariable, Handle,
    Literal, LocalVariable, MathFunction as M, Module, RelationalFunction, ScalarKind, Statement,
    SwitchValue, TypeInner, UnaryOperator,
};

/// One scalar.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum S {
    F(f32),
    I(i32),
    U(u32),
    B(bool),
}

/// A value.
#[derive(Debug, Clone, PartialEq)]
pub enum V {
    S(S),
    Vector(Vec<S>),
    /// The columns of a matrix, the elements of an array or the fields of a struct.
    Many(Vec<V>),
    Pointer(Root, Vec<usize>),
}

/// The variable that a pointer starts at.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Root {
    Global(Handle<GlobalVariable>),
    /// A local of the frame with this index.
    Local(usize, Handle<LocalVariable>),
}

enum Flow {
    Next,
    Break,
    Continue,
    Return(Option<V>),
}

/// The most statements one run executes.
const FUEL: usize = 1_000_000;

struct Frame<'m> {
    function: &'m Function,
    args: Vec<V>,
    locals: HashMap<Handle<LocalVariable>, V>,
    values: HashMap<Handle<E>, V>,
}

/// The state of a run.
pub struct Machine<'m> {
    module: &'m Module,
    globals: HashMap<Handle<GlobalVariable>, V>,
    frames: Vec<Frame<'m>>,
    fuel: usize,
    /// The invocation ran `discard`.
    pub discarded: bool,
}

impl<'m> Machine<'m> {
    pub fn new(module: &'m Module) -> Machine<'m> {
        let mut machine = Machine {
            module,
            globals: HashMap::new(),
            frames: Vec::new(),
            fuel: FUEL,
            discarded: false,
        };
        for (handle, var) in module.global_variables.iter() {
            if matches!(var.space, AddressSpace::Handle) {
                continue;
            }
            let value = match var.init {
                Some(init) => machine.constant(init),
                None => machine.zero(var.ty),
            };
            machine.globals.insert(handle, value);
        }
        machine
    }

    /// Sets the variable `name`.
    #[allow(dead_code)]
    pub fn set(&mut self, name: &str, value: V) {
        self.globals.insert(self.global(name), value);
    }

    /// The value of the variable `name`.
    #[allow(dead_code)]
    pub fn get(&self, name: &str) -> &V {
        &self.globals[&self.global(name)]
    }

    fn global(&self, name: &str) -> Handle<GlobalVariable> {
        let named = |v: &GlobalVariable| v.name.as_deref() == Some(name);
        let mut vars = self.module.global_variables.iter();
        vars.find(|(_, v)| named(v)).expect("a global").0
    }

    /// Runs the first entry point with `args` and returns its result.
    pub fn run(&mut self, args: Vec<V>) -> Option<V> {
        self.call(&self.module.entry_points[0].function, args)
    }

    fn call(&mut self, function: &'m Function, args: Vec<V>) -> Option<V> {
        self.frames.push(Frame {
            function,
            args,
            locals: HashMap::new(),
            values: HashMap::new(),
        });
        for (handle, local) in function.local_variables.iter() {
            let value = match local.init {
                Some(init) => self.eval(init),
                None => self.zero(local.ty),
            };
            self.frame().locals.insert(handle, value);
        }
        let flow = self.block(&function.body);
        self.frames.pop();
        match flow {
            Flow::Return(value) => value,
            _ => None,
        }
    }

    fn frame(&mut self) -> &mut Frame<'m> {
        self.frames.last_mut().expect("inside a function")
    }

    fn block(&mut self, block: &'m Block) -> Flow {
        for statement in block.iter() {
            let flow = self.statement(statement);
            if self.discarded || !matches!(flow, Flow::Next) {
                return flow;
            }
        }
        Flow::Next
    }

    fn statement(&mut self, statement: &'m Statement) -> Flow {
        self.fuel = self.fuel.checked_sub(1).expect("the shader does not end");
        match statement {
            Statement::Emit(range) => {
                for handle in range.clone() {
                    let value = self.compute(handle);
                    self.frame().values.insert(handle, value);
                }
            }
            Statement::Block(block) => return self.block(block),
            Statement::If {
                condition,
                accept,
                reject,
            } => {
                let taken = match self.eval(*condition) {
                    V::S(S::B(true)) => accept,
                    V::S(S::B(false)) => reject,
                    other => panic!("the condition {other:?}"),
                };
                return self.block(taken);
            }
            Statement::Switch { selector, cases } => {
                let value = match self.eval(*selector) {
                    V::S(S::I(i)) => SwitchValue::I32(i),
                    V::S(S::U(u)) => SwitchValue::U32(u),
                    other => panic!("the selector {other:?}"),
                };
                let at = |v: SwitchValue| cases.iter().position(|c| c.value == v);
                let first = at(value).or_else(|| at(SwitchValue::Default));
                for case in cases.iter().skip(first.expect("a default")) {
                    match self.block(&case.body) {
                        Flow::Next if case.fall_through => {}
                        Flow::Next | Flow::Break => break,
                        other => return other,
                    }
                }
            }
            Statement::Loop {
                body,
                continuing,
                break_if,
            } => loop {
                match self.block(body) {
                    Flow::Break => break,
                    Flow::Next | Flow::Continue => {}
                    other => return other,
                }
                if self.discarded {
                    break;
                }
                self.block(continuing);
                if let Some(cond) = break_if
                    && self.eval(*cond) == V::S(S::B(true))
                {
                    break;
                }
            },
            Statement::Break => return Flow::Break,
            Statement::Continue => return Flow::Continue,
            Statement::Return { value } => return Flow::Return(value.map(|v| self.eval(v))),
            Statement::Kill => self.discarded = true,
            Statement::Store { pointer, value } => {
                let (pointer, value) = (self.eval(*pointer), self.eval(*value));
                self.target(&pointer).set(value);
            }
            Statement::Call {
                function,
                arguments,
                result,
            } => {
                let args = arguments.iter().map(|a| self.eval(*a)).collect();
                let value = self.call(&self.module.functions[*function], args);
                if let (Some(result), Some(value)) = (result, value) {
                    self.frame().values.insert(*result, value);
                }
            }
            other => panic!("the statement {other:?}"),
        }
        Flow::Next
    }

    fn target(&mut self, pointer: &V) -> Slot<'_> {
        let V::Pointer(root, path) = pointer else {
            panic!("a store to {pointer:?}");
        };
        let mut place = match root {
            Root::Global(g) => self.globals.get_mut(g).expect("a variable"),
            Root::Local(frame, l) => self.frames[*frame].locals.get_mut(l).expect("a local"),
        };
        for (depth, &i) in path.iter().enumerate() {
            place = match place {
                V::Many(parts) => &mut parts[i],
                V::Vector(comps) => {
                    assert_eq!(depth + 1, path.len());
                    return Slot::Component(&mut comps[i]);
                }
                other => panic!("the index {i} into {other:?}"),
            };
        }
        Slot::Whole(place)
    }

    fn load(&mut self, pointer: &V) -> V {
        match self.target(pointer) {
            Slot::Whole(v) => v.clone(),
            Slot::Component(s) => V::S(*s),
        }
    }

    /// The value of an expression that is a constant, was emitted, or needs no
    /// emit.
    fn eval(&mut self, handle: Handle<E>) -> V {
        if let Some(value) = self.frame().values.get(&handle) {
            return value.clone();
        }
        self.compute(handle)
    }

    fn compute(&mut self, handle: Handle<E>) -> V {
        let depth = self.frames.len() - 1;
        let function = self.frame().function;
        match &function.expressions[handle] {
            E::FunctionArgument(i) => self.frame().args[*i as usize].clone(),
            E::GlobalVariable(g) => V::Pointer(Root::Global(*g), Vec::new()),
            E::LocalVariable(l) => V::Pointer(Root::Local(depth, *l), Vec::new()),
            E::Load { pointer } => {
                let pointer = self.eval(*pointer);
                self.load(&pointer)
            }
            other => {
                let other = other.clone();
                self.pure(&other, &mut |m, h| m.eval(h))
            }
        }
    }

    /// The value of a module-scope expression.
    fn constant(&mut self, handle: Handle<E>) -> V {
        let e = self.module.global_expressions[handle].clone();
        self.pure(&e, &mut |m, h| m.constant(h))
    }

    fn pure(&mut self, e: &E, ev: &mut dyn FnMut(&mut Self, Handle<E>) -> V) -> V {
        match e {
            E::Literal(literal) => V::S(match *literal {
                Literal::F32(f) => S::F(f),
                Literal::I32(i) => S::I(i),
                Literal::U32(u) => S::U(u),
                Literal::Bool(b) => S::B(b),
                other => panic!("the literal {other:?}"),
            }),
            E::Constant(c) => self.constant(self.module.constants[*c].init),
            E::ZeroValue(ty) => self.zero(*ty),
            E::Compose { ty, components } => {
                let parts: Vec<V> = components.iter().map(|c| ev(self, *c)).collect();
                match self.module.types[*ty].inner {
                    TypeInner::Vector { .. } => V::Vector(parts.iter().flat_map(scalars).collect()),
                    TypeInner::Matrix { rows, .. } if matches!(parts[0], V::S(_)) => {
                        let flat: Vec<S> = parts.iter().flat_map(scalars).collect();
                        let columns = flat.chunks(rows as usize);
                        V::Many(columns.map(|c| V::Vector(c.to_vec())).collect())
                    }
                    _ => V::Many(parts),
                }
            }
            E::Access { base, index } => {
                let index = match ev(self, *index) {
                    V::S(S::I(i)) => usize::try_from(i).expect("an index in range"),
                    V::S(S::U(u)) => u as usize,
                    other => panic!("the index {other:?}"),
                };
                element(ev(self, *base), index)
            }
            E::AccessIndex { base, index } => element(ev(self, *base), *index as usize),
            E::Splat { size, value } => {
                let value = scalars(&ev(self, *value))[0];
                V::Vector(vec![value; *size as usize])
            }
            E::Swizzle {
                size,
                vector,
                pattern,
            } => {
                let v = scalars(&ev(self, *vector));
                let picks = pattern.iter().take(*size as usize);
                V::Vector(picks.map(|c| v[*c as usize]).collect())
            }
            E::Unary { op, expr } => map(&ev(self, *expr), &|s| match (op, s) {
                (UnaryOperator::Negate, S::F(f)) => S::F(-f),
                (UnaryOperator::Negate, S::I(i)) => S::I(i.wrapping_neg()),
                (UnaryOperator::LogicalNot, S::B(b)) => S::B(!b),
                (UnaryOperator::BitwiseNot, S::I(i)) => S::I(!i),
                (UnaryOperator::BitwiseNot, S::U(u)) => S::U(!u),
                other => panic!("the operator {other:?}"),
            }),
            E::Binary { op, left, right } => {
                let (l, r) = (ev(self, *left), ev(self, *right));
                binary(*op, &l, &r)
            }
            E::Select {
                condition,
                accept,
                reject,
            } => {
                let (c, a, r) = (ev(self, *condition), ev(self, *accept), ev(self, *reject));
                match c {
                    V::S(S::B(c)) => {
                        if c {
                            a
                        } else {
                            r
                        }
                    }
                    _ => zip(&[&c, &a, &r], &|s| {
                        if s[0] == S::B(true) { s[1] } else { s[2] }
                    }),
                }
            }
            E::Relational { fun, argument } => {
                let v = scalars(&ev(self, *argument));
                V::S(S::B(match fun {
                    RelationalFunction::All => v.iter().all(|s| *s == S::B(true)),
                    RelationalFunction::Any => v.contains(&S::B(true)),
                    other => panic!("the function {other:?}"),
                }))
            }
            E::Math {
                fun,
                arg,
                arg1,
                arg2,
                arg3,
            } => {
                let args = [Some(*arg), *arg1, *arg2, *arg3];
                let args: Vec<V> = args.into_iter().flatten().map(|a| ev(self, a)).collect();
                math(*fun, &args)
            }
            E::As {
                expr,
                kind,
                convert,
            } => map(&ev(self, *expr), &|s| cast(s, *kind, convert.is_some())),
            E::ArrayLength(array) => {
                let pointer = ev(self, *array);
                match self.load(&pointer) {
                    V::Many(parts) => V::S(S::U(parts.len() as u32)),
                    other => panic!("the length of {other:?}"),
                }
            }
            other => panic!("the expression {other:?}"),
        }
    }

    pub fn zero(&self, ty: Handle<naga::Type>) -> V {
        let scalar = |kind| match kind {
            ScalarKind::Float => S::F(0.0),
            ScalarKind::Sint => S::I(0),
            ScalarKind::Uint => S::U(0),
            ScalarKind::Bool => S::B(false),
            other => panic!("the scalar {other:?}"),
        };
        match &self.module.types[ty].inner {
            TypeInner::Scalar(s) | TypeInner::Atomic(s) => V::S(scalar(s.kind)),
            TypeInner::Vector { size, scalar: s } => {
                V::Vector(vec![scalar(s.kind); *size as usize])
            }
            TypeInner::Matrix { columns, rows, .. } => {
                V::Many(vec![
                    V::Vector(vec![S::F(0.0); *rows as usize]);
                    *columns as usize
                ])
            }
            TypeInner::Array { base, size, .. } => {
                let len = match size {
                    naga::ArraySize::Constant(n) => n.get() as usize,
                    _ => 0,
                };
                V::Many(vec![self.zero(*base); len])
            }
            TypeInner::Struct { members, .. } => {
                V::Many(members.iter().map(|m| self.zero(m.ty)).collect())
            }
            other => panic!("the type {other:?}"),
        }
    }
}

/// The memory that a pointer names: a value, or one component of a vector.
enum Slot<'a> {
    Whole(&'a mut V),
    Component(&'a mut S),
}

impl Slot<'_> {
    fn set(self, value: V) {
        match (self, value) {
            (Slot::Whole(v), value) => *v = value,
            (Slot::Component(s), V::S(value)) => *s = value,
            (_, value) => panic!("a component cannot hold {value:?}"),
        }
    }
}

/// The scalars in a value, in order.
pub fn scalars(v: &V) -> Vec<S> {
    match v {
        V::S(s) => vec![*s],
        V::Vector(v) => v.clone(),
        V::Many(parts) => parts.iter().flat_map(scalars).collect(),
        V::Pointer(..) => panic!("a pointer has no components"),
    }
}

fn element(base: V, index: usize) -> V {
    match base {
        V::Vector(v) => V::S(v[index]),
        V::Many(mut v) => v.swap_remove(index),
        V::Pointer(root, mut path) => {
            path.push(index);
            V::Pointer(root, path)
        }
        V::S(_) => panic!("a scalar has no elements"),
    }
}

fn map(v: &V, f: &dyn Fn(S) -> S) -> V {
    zip(&[v], &|s| f(s[0]))
}

/// Applies `f` to each component; a scalar repeats.
fn zip(values: &[&V], f: &dyn Fn(&[S]) -> S) -> V {
    let many = values.iter().find_map(|v| match v {
        V::Many(parts) => Some(parts.len()),
        _ => None,
    });
    if let Some(n) = many {
        let part = |v: &&V, i: usize| match v {
            V::Many(parts) => parts[i].clone(),
            other => (*other).clone(),
        };
        let rows = (0..n).map(|i| {
            let row: Vec<V> = values.iter().map(|v| part(v, i)).collect();
            zip(&row.iter().collect::<Vec<_>>(), f)
        });
        return V::Many(rows.collect());
    }
    let parts: Vec<Vec<S>> = values.iter().map(|v| scalars(v)).collect();
    let n = parts.iter().map(Vec::len).max().expect("a value");
    let at = |p: &Vec<S>, i: usize| p[if p.len() == 1 { 0 } else { i }];
    let out: Vec<S> = (0..n)
        .map(|i| f(&parts.iter().map(|p| at(p, i)).collect::<Vec<_>>()))
        .collect();
    if values.iter().all(|v| matches!(v, V::S(_))) {
        V::S(out[0])
    } else {
        V::Vector(out)
    }
}

fn floats(v: &V) -> Vec<f32> {
    let float = |s: S| match s {
        S::F(f) => f,
        other => panic!("{other:?} is not a float"),
    };
    scalars(v).into_iter().map(float).collect()
}

fn binary(op: B, l: &V, r: &V) -> V {
    if op == B::Multiply {
        let vector = |c: Vec<f32>| V::Vector(c.into_iter().map(S::F).collect());
        // The columns of `m` times the components of `v`.
        let times = |m: &[V], v: &[f32]| {
            let mut sum = vec![0.0; floats(&m[0]).len()];
            for (column, x) in m.iter().zip(v) {
                for (s, c) in sum.iter_mut().zip(floats(column)) {
                    *s += c * x;
                }
            }
            vector(sum)
        };
        match (l, r) {
            (V::Many(m), V::Vector(_)) => return times(m, &floats(r)),
            (V::Vector(_), V::Many(m)) => {
                let v = floats(l);
                let dot = |c: &V| floats(c).iter().zip(&v).map(|(a, b)| a * b).sum();
                return vector(m.iter().map(dot).collect());
            }
            (V::Many(a), V::Many(b)) => {
                return V::Many(b.iter().map(|c| times(a, &floats(c))).collect());
            }
            _ => {}
        }
    }
    zip(&[l, r], &|s| scalar_binary(op, s[0], s[1]))
}

fn scalar_binary(op: B, l: S, r: S) -> S {
    match (l, r) {
        (S::F(a), S::F(b)) => match op {
            B::Add => S::F(a + b),
            B::Subtract => S::F(a - b),
            B::Multiply => S::F(a * b),
            B::Divide => S::F(a / b),
            B::Modulo => S::F(a % b),
            _ => S::B(compare(op, a.partial_cmp(&b))),
        },
        (S::I(a), S::I(b)) => match op {
            B::Add => S::I(a.wrapping_add(b)),
            B::Subtract => S::I(a.wrapping_sub(b)),
            B::Multiply => S::I(a.wrapping_mul(b)),
            // WGSL: a division by zero gives the dividend, a remainder 0.
            B::Divide => S::I(if b == 0 { a } else { a.wrapping_div(b) }),
            B::Modulo => S::I(if b == 0 { 0 } else { a.wrapping_rem(b) }),
            B::And => S::I(a & b),
            B::InclusiveOr => S::I(a | b),
            B::ExclusiveOr => S::I(a ^ b),
            _ => S::B(compare(op, Some(a.cmp(&b)))),
        },
        (S::U(a), S::U(b)) => match op {
            B::Add => S::U(a.wrapping_add(b)),
            B::Subtract => S::U(a.wrapping_sub(b)),
            B::Multiply => S::U(a.wrapping_mul(b)),
            B::Divide => S::U(a.checked_div(b).unwrap_or(a)),
            B::Modulo => S::U(a.checked_rem(b).unwrap_or(0)),
            B::And => S::U(a & b),
            B::InclusiveOr => S::U(a | b),
            B::ExclusiveOr => S::U(a ^ b),
            B::ShiftLeft => S::U(a << (b % 32)),
            B::ShiftRight => S::U(a >> (b % 32)),
            _ => S::B(compare(op, Some(a.cmp(&b)))),
        },
        (S::I(a), S::U(b)) => match op {
            B::ShiftLeft => S::I(a << (b % 32)),
            B::ShiftRight => S::I(a >> (b % 32)),
            _ => panic!("{l:?} {op:?} {r:?}"),
        },
        (S::B(a), S::B(b)) => S::B(match op {
            B::And | B::LogicalAnd => a & b,
            B::InclusiveOr | B::LogicalOr => a | b,
            B::Equal => a == b,
            B::NotEqual => a != b,
            _ => panic!("{l:?} {op:?} {r:?}"),
        }),
        _ => panic!("{l:?} {op:?} {r:?}"),
    }
}

fn compare(op: B, order: Option<std::cmp::Ordering>) -> bool {
    use std::cmp::Ordering::{Equal, Greater, Less};
    match op {
        B::Equal => order == Some(Equal),
        B::NotEqual => order != Some(Equal),
        B::Less => order == Some(Less),
        B::LessEqual => matches!(order, Some(Less | Equal)),
        B::Greater => order == Some(Greater),
        B::GreaterEqual => matches!(order, Some(Greater | Equal)),
        other => panic!("the operator {other:?}"),
    }
}

fn cast(s: S, kind: ScalarKind, convert: bool) -> S {
    if !convert {
        let bits = match s {
            S::F(f) => f.to_bits(),
            S::I(i) => i as u32,
            S::U(u) => u,
            S::B(_) => panic!("a bitcast of a bool"),
        };
        return match kind {
            ScalarKind::Float => S::F(f32::from_bits(bits)),
            ScalarKind::Sint => S::I(bits as i32),
            ScalarKind::Uint => S::U(bits),
            other => panic!("a bitcast to {other:?}"),
        };
    }
    match (s, kind) {
        // Between `i32` and `u32` the bits stay the same.
        (S::I(i), ScalarKind::Uint) => S::U(i as u32),
        (S::U(u), ScalarKind::Sint) => S::I(u as i32),
        _ => {
            let v = match s {
                S::F(f) => f64::from(f),
                S::I(i) => f64::from(i),
                S::U(u) => f64::from(u),
                S::B(b) => f64::from(u8::from(b)),
            };
            match kind {
                ScalarKind::Float => S::F(v as f32),
                ScalarKind::Sint => S::I(v as i32),
                ScalarKind::Uint => S::U(v as u32),
                ScalarKind::Bool => S::B(v != 0.0),
                other => panic!("a conversion to {other:?}"),
            }
        }
    }
}

fn math(fun: M, args: &[V]) -> V {
    let refs: Vec<&V> = args.iter().collect();
    let all = || floats(&args[0]);
    let dot = |a: &[f32], b: &[f32]| a.iter().zip(b).map(|(x, y)| x * y).sum::<f32>();
    let float = |f: f32| V::S(S::F(f));
    let scaled = |v: &[f32], k: f32| V::Vector(v.iter().map(|x| S::F(x * k)).collect());
    match fun {
        M::Dot => {
            let products = zip(&refs, &|s| scalar_binary(B::Multiply, s[0], s[1]));
            let sum = |a, b| scalar_binary(B::Add, a, b);
            return V::S(
                scalars(&products)
                    .into_iter()
                    .reduce(sum)
                    .expect("a vector"),
            );
        }
        M::Length => return float(dot(&all(), &all()).sqrt()),
        M::Distance => {
            let d: Vec<f32> = all()
                .iter()
                .zip(floats(&args[1]))
                .map(|(a, b)| a - b)
                .collect();
            return float(dot(&d, &d).sqrt());
        }
        M::Normalize => return scaled(&all(), 1.0 / dot(&all(), &all()).sqrt()),
        M::Cross => {
            let (a, b) = (all(), floats(&args[1]));
            let c = |i: usize, j: usize| S::F(a[i] * b[j] - a[j] * b[i]);
            return V::Vector(vec![c(1, 2), c(2, 0), c(0, 1)]);
        }
        M::Reflect => {
            let (i, n) = (all(), floats(&args[1]));
            let k = 2.0 * dot(&n, &i);
            let out = i.iter().zip(&n).map(|(i, n)| S::F(i - k * n));
            return V::Vector(out.collect());
        }
        M::Refract => {
            let (i, n, eta) = (all(), floats(&args[1]), floats(&args[2])[0]);
            let d = dot(&n, &i);
            let k = 1.0 - eta * eta * (1.0 - d * d);
            if k < 0.0 {
                return scaled(&i, 0.0);
            }
            let out = i.iter().zip(&n);
            return V::Vector(
                out.map(|(i, n)| S::F(eta * i - (eta * d + k.sqrt()) * n))
                    .collect(),
            );
        }
        M::FaceForward => {
            let flip = dot(&floats(&args[1]), &floats(&args[2])) >= 0.0;
            return scaled(&all(), if flip { -1.0 } else { 1.0 });
        }
        M::Dot4U8Packed | M::Dot4I8Packed => {
            let signed = fun == M::Dot4I8Packed;
            let (a, b) = (bytes(&args[0], signed), bytes(&args[1], signed));
            let sum = a.iter().zip(&b).map(|(a, b)| a * b).sum::<i32>();
            return V::S(if signed { S::I(sum) } else { S::U(sum as u32) });
        }
        M::Unpack4xU8 => {
            let parts = bytes(&args[0], false).into_iter();
            return V::Vector(parts.map(|b| S::U(b as u32)).collect());
        }
        M::Unpack4xI8 => {
            let parts = bytes(&args[0], true).into_iter();
            return V::Vector(parts.map(S::I).collect());
        }
        M::Pack4xU8 | M::Pack4xI8 | M::Pack4xU8Clamp | M::Pack4xI8Clamp => {
            let parts = scalars(&args[0]).into_iter().map(|s| match (fun, s) {
                (M::Pack4xU8Clamp, S::U(u)) => u.min(255) as u8,
                (M::Pack4xI8Clamp, S::I(i)) => i.clamp(-128, 127) as u8,
                (_, S::U(u)) => u as u8,
                (_, S::I(i)) => i as u8,
                other => panic!("{other:?}"),
            });
            let parts: Vec<u8> = parts.collect();
            let parts = parts.try_into().expect("four components");
            return V::S(S::U(u32::from_le_bytes(parts)));
        }
        M::Unpack2x16float => {
            let V::S(S::U(x)) = args[0] else {
                panic!("{fun:?} of {args:?}");
            };
            return V::Vector(vec![S::F(half(x as u16)), S::F(half((x >> 16) as u16))]);
        }
        M::Transpose | M::Determinant => {
            let V::Many(columns) = &args[0] else {
                panic!("{fun:?} of {args:?}");
            };
            let c: Vec<Vec<f32>> = columns.iter().map(floats).collect();
            if fun == M::Determinant {
                return float(determinant(&c));
            }
            let rows = (0..c[0].len()).map(|r| V::Vector(c.iter().map(|c| S::F(c[r])).collect()));
            return V::Many(rows.collect());
        }
        _ => {}
    }
    zip(&refs, &|s| scalar_math(fun, s))
}

/// The bytes of a uint, from the low one.
fn bytes(v: &V, signed: bool) -> Vec<i32> {
    let V::S(S::U(x)) = v else {
        panic!("the bytes of {v:?}");
    };
    let byte = |b| match signed {
        true => i32::from(b as i8),
        false => i32::from(b),
    };
    x.to_le_bytes().map(byte).to_vec()
}

/// The value of a 16-bit float.
fn half(bits: u16) -> f32 {
    let mantissa = f32::from(bits & 0x3ff);
    let size = match i32::from(bits >> 10 & 31) {
        0 => mantissa * 2f32.powi(-24),
        31 if mantissa == 0.0 => f32::INFINITY,
        31 => f32::NAN,
        e => (1024.0 + mantissa) * 2f32.powi(e - 25),
    };
    if bits >> 15 == 1 { -size } else { size }
}

fn determinant(m: &[Vec<f32>]) -> f32 {
    if m.len() == 1 {
        return m[0][0];
    }
    (0..m.len())
        .map(|i| {
            let minor: Vec<Vec<f32>> = (0..m.len())
                .filter(|&k| k != i)
                .map(|k| m[k][1..].to_vec())
                .collect();
            let sign = if i % 2 == 0 { 1.0 } else { -1.0 };
            sign * m[i][0] * determinant(&minor)
        })
        .sum()
}

fn scalar_math(fun: M, s: &[S]) -> S {
    if let S::F(x) = s[0] {
        let arg = |i: usize| match s[i] {
            S::F(f) => f,
            other => panic!("{fun:?} of {other:?}"),
        };
        return S::F(match fun {
            M::Abs => x.abs(),
            M::Min => x.min(arg(1)),
            M::Max => x.max(arg(1)),
            M::Clamp => x.max(arg(1)).min(arg(2)),
            M::Saturate => x.clamp(0.0, 1.0),
            M::Cos => x.cos(),
            M::Cosh => x.cosh(),
            M::Sin => x.sin(),
            M::Sinh => x.sinh(),
            M::Tan => x.tan(),
            M::Tanh => x.tanh(),
            M::Acos => x.acos(),
            M::Asin => x.asin(),
            M::Atan => x.atan(),
            M::Atan2 => x.atan2(arg(1)),
            M::Radians => x.to_radians(),
            M::Degrees => x.to_degrees(),
            M::Ceil => x.ceil(),
            M::Floor => x.floor(),
            M::Round => x.round_ties_even(),
            M::Fract => x - x.floor(),
            M::Trunc => x.trunc(),
            M::Exp => x.exp(),
            M::Exp2 => x.exp2(),
            M::Log => x.ln(),
            M::Log2 => x.log2(),
            M::Pow => x.powf(arg(1)),
            M::Fma => x * arg(1) + arg(2),
            M::Mix => x * (1.0 - arg(2)) + arg(1) * arg(2),
            M::Step => f32::from(u8::from(arg(1) >= x)),
            M::SmoothStep => {
                let t = ((arg(2) - x) / (arg(1) - x)).clamp(0.0, 1.0);
                t * t * (3.0 - 2.0 * t)
            }
            M::Sign if x == 0.0 => 0.0,
            M::Sign => x.signum(),
            M::Sqrt => x.sqrt(),
            M::InverseSqrt => x.sqrt().recip(),
            other => panic!("the function {other:?}"),
        });
    }
    // The bits of an integer, as WGSL counts them.
    let (bits, signed) = match s[0] {
        S::I(i) => (i as u32, true),
        S::U(u) => (u, false),
        _ => panic!("{fun:?} of {s:?}"),
    };
    let bits_of = |i: usize| match s[i] {
        S::I(i) => i as u32,
        S::U(u) => u,
        other => panic!("{fun:?} of {other:?}"),
    };
    let less = |a: u32, b: u32| {
        if signed {
            (a as i32) < (b as i32)
        } else {
            a < b
        }
    };
    let low = |a, b| if less(a, b) { a } else { b };
    let high = |a, b| if less(a, b) { b } else { a };
    let field = |i: usize| {
        (
            bits_of(i).min(32),
            bits_of(i + 1).min(32 - bits_of(i).min(32)),
        )
    };
    let out = match fun {
        M::Abs if signed => (bits as i32).unsigned_abs(),
        M::Abs => bits,
        M::Min => low(bits, bits_of(1)),
        M::Max => high(bits, bits_of(1)),
        M::Clamp => low(high(bits, bits_of(1)), bits_of(2)),
        M::Sign => (bits as i32).signum() as u32,
        M::CountOneBits => bits.count_ones(),
        M::ReverseBits => bits.reverse_bits(),
        M::CountLeadingZeros => bits.leading_zeros(),
        M::CountTrailingZeros => bits.trailing_zeros(),
        M::FirstTrailingBit if bits == 0 => u32::MAX,
        M::FirstTrailingBit => bits.trailing_zeros(),
        M::FirstLeadingBit => {
            let x = if signed && (bits as i32) < 0 {
                !bits
            } else {
                bits
            };
            31u32.wrapping_sub(x.leading_zeros())
        }
        M::ExtractBits => {
            let (offset, count) = field(1);
            match (count, signed) {
                (0, _) => 0,
                (_, true) => (((bits << (32 - offset - count)) as i32) >> (32 - count)) as u32,
                (_, false) => (bits << (32 - offset - count)) >> (32 - count),
            }
        }
        M::InsertBits => {
            let (offset, count) = field(2);
            let mask = match count {
                0 => 0,
                n => (u32::MAX >> (32 - n)) << offset,
            };
            (bits & !mask) | (bits_of(1).checked_shl(offset).unwrap_or(0) & mask)
        }
        other => panic!("the function {other:?}"),
    };
    if signed { S::I(out as i32) } else { S::U(out) }
}
