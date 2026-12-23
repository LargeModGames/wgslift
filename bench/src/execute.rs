//! Runs the WGSL of every pipeline and compares it with Direct3D.
//!
//! The translators rename things, so the case gives a register to each resource, and the shifts
//! of `tools.toml` make it a binding. Only a pipeline with `names` has other bindings. The
//! offsets of a constant buffer come from the listing of DXC, not from wgslift.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::Duration;

use conformance::case::{Case, Dialect, Reference, Scalar, Stage, Uniform};
use conformance::compare::{Comparison, Tensor, compare};
use conformance::engine::{Engine, Options as EngineOptions};
use conformance::gpu::Gpu;
use conformance::layout::Leaf;
use conformance::report::{Backend, Class};
use conformance::translate::{Program, UniformBuffer};
use naga::{AddressSpace, Module, TypeInner};
use serde::{Deserialize, Serialize};

use crate::coverage::{self, Attempt};
use crate::inproc::validate;
use crate::log::{Lines, Run};
use crate::shaders::{self, Shader};
use crate::tools::{self, End, Files, Pipeline, Tools};

/// The time for one pipeline and one case, with the start of the devices.
const LIMIT: Duration = Duration::from_secs(120);

pub struct Options {
    pub cases: PathBuf,
    pub results: PathBuf,
    pub work: PathBuf,
    pub note: String,
    pub backend: String,
    /// Uses the software adapter of Windows in place of the graphics card.
    pub warp: bool,
    pub wgslift: PathBuf,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Row {
    pub case: String,
    pub title: String,
    pub tool: String,
    pub backend: String,
    /// The step whose WGSL ran.
    pub step: String,
    pub result: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub detail: String,
}

/// Runs each pair of a case and a pipeline in its own process: a shader that hangs or
/// breaks the device spoils no other result.
pub fn run(tools: &Tools, options: &Options) -> Result<(), String> {
    let pinned = tools.program("dxc").and_then(Path::parent);
    let used = std::env::var_os("WGSLIFT_DXC_DIR").map(PathBuf::from);
    if pinned.is_none() || used.as_deref() != pinned {
        return Err("set WGSLIFT_DXC_DIR to the folder of the pinned DXC".to_string());
    }
    Run::open(&options.results, tools, &options.note)?;
    let mut cases: Vec<PathBuf> = std::fs::read_dir(&options.cases)
        .map_err(|e| format!("cannot read {}: {e}", options.cases.display()))?
        .filter_map(|entry| Some(entry.ok()?.path()))
        .filter(|path| path.extension().is_some_and(|e| e == "hlsl"))
        .collect();
    cases.sort();
    let backend = match options.warp {
        true => format!("{} on WARP", options.backend),
        false => options.backend.clone(),
    };
    let file = options.results.join("execute.jsonl");
    let done: HashSet<(String, String, String)> = match file.is_file() {
        true => shaders::lines::<Row>(&file)?
            .into_iter()
            .map(|r| (r.case, r.tool, r.backend))
            .collect(),
        false => HashSet::new(),
    };
    let log = Lines::open(file)?;
    let files = Files::new(options.work.join("execute"))?;
    let program = std::env::current_exe().map_err(|e| e.to_string())?;
    for path in &cases {
        let case = name(path);
        for pipeline in tools.pipelines() {
            if done.contains(&(case.clone(), pipeline.name.clone(), backend.clone())) {
                continue;
            }
            let out = files.dir.join("row.json");
            let _ = std::fs::remove_file(&out);
            let mut args: Vec<std::ffi::OsString> = vec!["case".into()];
            args.extend(["--wgslift".into(), (&options.wgslift).into()]);
            args.extend(["--case".into(), path.into(), "--only".into()]);
            args.extend([(&pipeline.name).into(), "--out".into(), out.clone().into()]);
            args.extend(["--backend".into(), (&options.backend).into()]);
            if options.warp {
                args.push("--warp".into());
            }
            // The child can also end because of a defect of wgpu or of a driver, so a run
            // without a result says nothing about the pipeline. It gets one more try.
            let mut ends = Vec::new();
            let row = loop {
                let done = tools::run(&program, &args, &files.dir, Some(&files.log), LIMIT)
                    .map_err(|e| e.to_string())?;
                let row = std::fs::read_to_string(&out).ok();
                if let Some(row) = row.and_then(|text| serde_json::from_str::<Row>(&text).ok()) {
                    break row;
                }
                ends.push(format!("{:?}", done.end));
                if ends.len() == 2 {
                    break Row {
                        case: case.clone(),
                        title: title(path),
                        tool: pipeline.name.clone(),
                        backend: String::new(),
                        step: String::new(),
                        result: "inconclusive".into(),
                        detail: "no result".into(),
                    };
                }
            };
            let detail = match ends.is_empty() {
                true => row.detail,
                false => format!("{} (runs that broke off: {})", row.detail, ends.join(", ")),
            };
            let row = Row { detail, ..row };
            eprintln!("{case}, {}: {} {}", pipeline.name, row.result, row.detail);
            log.add(&Row {
                backend: backend.clone(),
                ..row
            })?;
        }
    }
    Ok(())
}

fn name(path: &Path) -> String {
    let stem = path.file_stem().unwrap_or_default();
    stem.to_string_lossy().into_owned()
}

/// The first line of a case says what it tests.
fn title(path: &Path) -> String {
    let text = std::fs::read_to_string(path).unwrap_or_default();
    let line = text.lines().next().unwrap_or_default();
    line.trim_start_matches("//! #").trim().to_string()
}

/// The child process: one case and one pipeline.
pub fn one(
    tools: &Tools,
    path: &Path,
    pipeline: &str,
    backend: &str,
    warp: bool,
    work: &Path,
) -> Result<Row, String> {
    let case = conformance::directive::load(path, &name(path))?;
    let mut pipelines = tools.pipelines();
    let pipeline = pipelines
        .find(|p| p.name == pipeline)
        .ok_or("no such pipeline")?;
    // FXC does not know HLSL 2021, so only those cases leave it out.
    let claimed = case.references != [Reference::D3d12]
        || pipeline
            .scope
            .iter()
            .any(|language| language == "hlsl-2021");
    let scoped = |result: &str| match result {
        "differs" | "invalid" | "no WGSL" if !claimed => "out of scope".to_string(),
        _ => result.to_string(),
    };
    let mut row = Row {
        case: name(path),
        title: title(path),
        tool: pipeline.name.clone(),
        backend: String::new(),
        step: String::new(),
        result: String::new(),
        detail: String::new(),
    };
    let mut fail = |result: &str, detail: String| {
        (row.result, row.detail) = (scoped(result), detail);
        Ok(row.clone())
    };
    let backend = match backend {
        "vulkan" => Backend::Vulkan,
        _ => Backend::Dx12,
    };

    // Direct3D 11 with FXC and Direct3D 12 with DXC have to agree.
    let mut engine = Engine::new(EngineOptions {
        backends: Vec::new(),
        warp,
        ..Default::default()
    });
    let mut reference: Option<Vec<Tensor>> = None;
    for (target, result) in engine.outputs(&case).runs {
        let tensors = match result {
            Ok(tensors) => tensors,
            Err(failure) => return fail("inconclusive", format!("{target}: {}", failure.detail)),
        };
        if let Some(first) = &reference {
            let same = compare(first, &tensors, |n| case.tolerance_of(n), 1)?;
            if let Some(text) = difference(&same) {
                return fail("inconclusive", format!("the references differ: {text}"));
            }
        }
        reference = Some(tensors);
    }
    let reference = reference.ok_or("the case has no reference")?;

    let files = Files::new(work.join("execute").join("one"))?;
    let shader = shader(&case, path);
    // The first WGSL that both validators accept, else the first that naga accepts.
    let mut chosen: Option<(String, String, bool)> = None;
    let mut refused: Vec<Attempt> = Vec::new();
    for step in &pipeline.step {
        let attempt = coverage::attempt(tools, &shader, pipeline, &step.more, &files)?;
        let verdict = attempt.raw;
        if verdict.is_some_and(|v| v.naga && (v.tint || chosen.is_none())) {
            let wgsl = std::fs::read_to_string(&files.wgsl).map_err(|e| e.to_string())?;
            let both = verdict.is_some_and(|v| v.tint);
            chosen = Some((step.name.clone(), wgsl, both));
            if both {
                break;
            }
        }
        refused.push(attempt);
    }
    let Some((step, wgsl, both)) = chosen else {
        let raw: Vec<_> = refused.iter().filter_map(|a| a.raw).collect();
        let result = match raw.is_empty() {
            // wgpu uses naga, so it cannot run this WGSL. Another WebGPU can.
            false if raw.iter().any(|v| v.tint) => "not run",
            false => "invalid",
            true => "no WGSL",
        };
        let mut messages: Vec<String> = refused.into_iter().map(|a| a.message).collect();
        messages.dedup();
        return fail(result, messages.join("; then "));
    };

    let bytes = constants(tools, &case, &shader, &files)?;
    let plan = |declared| Plan::new(&case, &shader, pipeline, &wgsl, &bytes, declared);
    let mut run = |plan: Plan| -> Result<Vec<Tensor>, (bool, String)> {
        let mut gpu = Gpu::new(backend, warp, false).map_err(|e| (false, e))?;
        let outputs = gpu.run(&plan.case, &plan.program);
        let outputs = outputs.map_err(|f| (f.class == Class::WgslInvalid, f.detail))?;
        plan.back(&case, outputs).map_err(|e| (false, e))
    };
    let check = |outputs: &[Tensor]| -> Result<Option<String>, String> {
        let same = compare(&reference, outputs, |n| case.tolerance_of(n), 1)?;
        Ok(difference(&same))
    };
    let (result, detail) = match plan(false).map(&mut run) {
        Err(error) => ("inconclusive", error),
        Ok(Err((true, error))) => ("invalid", error),
        Ok(Err((false, error))) => ("inconclusive", error),
        Ok(Ok(outputs)) => match check(&outputs)? {
            None => ("match", String::new()),
            Some(raw) => match plan(true).map(&mut run) {
                Ok(Ok(outputs)) => match check(&outputs)? {
                    None => ("layout only", raw),
                    Some(text) => ("differs", text),
                },
                Ok(Err((_, error))) | Err(error) => ("inconclusive", format!("{raw}; {error}")),
            },
        },
    };
    let note = if both { "" } else { " (Tint rejects it)" };
    Ok(Row {
        step: format!("{step}{note}"),
        result: scoped(result),
        detail: detail.lines().next().unwrap_or_default().to_string(),
        ..row
    })
}

/// The first difference outside the tolerance, as text.
fn difference(comparison: &Comparison) -> Option<String> {
    let first = comparison.first.first();
    (comparison.failed > 0).then(|| match first {
        Some(d) => format!(
            "{} of {} values, first {}: Direct3D {}, here {}",
            comparison.failed, comparison.compared, d.place, d.left, d.right
        ),
        None => format!("{} values", comparison.failed),
    })
}

fn shader(case: &Case, path: &Path) -> Shader {
    let stage = match case.stage {
        Stage::Pixel { .. } => "pixel",
        Stage::Compute { .. } => "compute",
    };
    let language = match case.dialect {
        Dialect::D3d9 => "d3d9",
        Dialect::Modern => "hlsl-2021",
    };
    Shader::of_file(path.to_path_buf(), &case.entry, stage, language)
}

/// The number that a register gets with the shifts of `tools.toml`.
fn binding(register: &str) -> Option<u32> {
    let number: u32 = register.get(1..)?.parse().ok()?;
    let shift = match register.as_bytes()[0] {
        b'b' => 0,
        b't' => 100,
        b's' => 300,
        b'u' => 500,
        _ => return None,
    };
    Some(shift + number)
}

/// The name of the resource at each binding: the word before `: register(t0)`.
fn registers(hlsl: &str) -> BTreeMap<u32, String> {
    let mut out = BTreeMap::new();
    let mut parts = hlsl.split(": register(");
    let mut before = parts.next().unwrap_or_default();
    for part in parts {
        let register = part.split(')').next().unwrap_or_default().trim();
        let name = before.split_whitespace().last().unwrap_or_default();
        if let Some(binding) = binding(register) {
            out.insert(binding, name.to_string());
        }
        before = part;
    }
    out
}

/// The vectors of each constant buffer by their offsets in Direct3D, and its size.
type Constants = HashMap<u32, (BTreeMap<u32, Vec<u32>>, u32)>;

fn constants(
    tools: &Tools,
    case: &Case,
    shader: &Shader,
    files: &Files,
) -> Result<Constants, String> {
    let mut out = Constants::new();
    if case.uniforms.is_empty() {
        return Ok(out);
    }
    let end = tools.run(&tools.manifest.listing, shader, "", files, LIMIT)?;
    if end.end != End::Success {
        return Err("DXC has no listing for the case".to_string());
    }
    let listing = std::fs::read_to_string(&files.log).map_err(|e| e.to_string())?;
    for (binding, name) in registers(&case.hlsl) {
        if binding >= 100 {
            continue;
        }
        let (members, size) = members(&listing, &name)?;
        let mut words = BTreeMap::new();
        for member in &members {
            let value = case.uniforms.iter().find(|u| u.name == member.name);
            let value = value.ok_or(format!("the case has no value for `{}`", member.name))?;
            for (i, word) in (0..member.rows * member.columns * member.count).zip(&value.words) {
                let word = value.scalar.convert(*word, member.scalar);
                let (vector, lane) = member.at(i);
                let vector: &mut Vec<u32> = words.entry(vector).or_default();
                vector.resize(vector.len().max(lane + 1), 0);
                vector[lane] = word;
            }
        }
        out.insert(binding, (words, size));
    }
    Ok(out)
}

/// One member of a constant buffer.
#[derive(Debug, PartialEq)]
struct Member {
    name: String,
    offset: u32,
    scalar: Scalar,
    rows: u32,
    columns: u32,
    count: u32,
    column_major: bool,
}

impl Member {
    /// The offset of the vector of a component, and the place in it. The components count
    /// row by row.
    fn at(&self, component: u32) -> (u32, usize) {
        let each = self.rows * self.columns;
        let (element, rest) = (component / each, component % each);
        let (row, column) = (rest / self.columns, rest % self.columns);
        let (vector, lane) = match self.column_major {
            true => (column, row),
            false => (row, column),
        };
        let vectors = if self.column_major {
            self.columns
        } else {
            self.rows
        };
        (
            self.offset + 16 * (element * vectors + vector),
            lane as usize,
        )
    }
}

/// Reads the members of `cbuffer name` from the listing of DXC.
fn members(listing: &str, name: &str) -> Result<(Vec<Member>, u32), String> {
    let head = format!("; cbuffer {name}");
    let lines = listing.lines().skip_while(|l| l.trim_end() != head).skip(1);
    // The members of each open struct. The name of a struct comes after its members.
    let mut open: Vec<Vec<Member>> = Vec::new();
    for line in lines {
        let line = line.trim_start_matches(';').trim();
        let (text, note) = line.split_once("; Offset:").unwrap_or((line, ""));
        let text = text.trim().trim_end_matches(';');
        if text == "{" {
            open.push(Vec::new());
        } else if let Some(own) = text.strip_prefix('}') {
            let own = own.trim();
            let inner = open.pop().ok_or("an unknown listing")?;
            if let Some((_, size)) = note.split_once("Size:") {
                let size = size.trim().parse().map_err(|_| "an unknown size")?;
                return Ok((inner, size));
            }
            if own.contains('[') {
                return Err(format!("`{own}` is an array of structs"));
            }
            let outer = open.last_mut().ok_or("an unknown listing")?;
            outer.extend(inner.into_iter().map(|m| Member {
                name: format!("{own}.{}", m.name),
                ..m
            }));
        } else if !note.is_empty() {
            let offset = note.trim().parse().map_err(|_| "an unknown offset")?;
            let member = member(text, offset).ok_or(format!("an unknown type in `{text}`"))?;
            open.last_mut().ok_or("an unknown listing")?.push(member);
        }
    }
    Err(format!("the listing has no `{name}`"))
}

/// Parses `row_major float2x3 name[4]`.
fn member(text: &str, offset: u32) -> Option<Member> {
    let column_major = !text.starts_with("row_major");
    let mut words = text.split_whitespace().rev();
    let (name, ty) = (words.next()?, words.next()?);
    let (name, count) = match name.split_once('[') {
        Some((name, count)) => (name, count.trim_end_matches(']').parse().ok()?),
        None => (name, 1),
    };
    let base = ty.trim_end_matches(|c: char| c.is_ascii_digit() || c == 'x');
    let digits = |i: usize| ty[base.len()..].split('x').nth(i)?.parse::<u32>().ok();
    let (rows, columns) = match (digits(0), digits(1)) {
        (Some(rows), Some(columns)) => (rows, columns),
        (columns, _) => (1, columns.unwrap_or(1)),
    };
    Some(Member {
        name: name.to_string(),
        offset,
        scalar: match base {
            "float" => Scalar::F32,
            "int" => Scalar::I32,
            "uint" => Scalar::U32,
            "bool" => Scalar::Bool,
            _ => return None,
        },
        rows,
        columns,
        count,
        column_major: column_major && rows > 1,
    })
}

/// Where the words of one buffer are in the memory that the WGSL declares.
#[derive(Debug, PartialEq)]
struct Shape {
    base: u32,
    stride: u32,
    /// The offsets of the scalars in one element.
    scalars: Vec<u32>,
}

impl Shape {
    fn of(module: &Module, ty: naga::Handle<naga::Type>) -> Result<Shape, String> {
        // A buffer is an array, or a struct whose last member is one.
        let (ty, base) = match &module.types[ty].inner {
            TypeInner::Struct { members, .. } => {
                let last = members.last().ok_or("an empty struct")?;
                match module.types[last.ty].inner {
                    TypeInner::Array { .. } => (last.ty, last.offset),
                    _ => (ty, 0),
                }
            }
            _ => (ty, 0),
        };
        match module.types[ty].inner {
            TypeInner::Array {
                base: element,
                stride,
                ..
            } => Shape::of_element(module, element, base, stride),
            _ => Err("a storage buffer that is no array".to_string()),
        }
    }

    fn of_element(
        module: &Module,
        ty: naga::Handle<naga::Type>,
        base: u32,
        stride: u32,
    ) -> Result<Shape, String> {
        let mut vectors = Vec::new();
        add_vectors(module, ty, 0, &mut vectors)?;
        let lanes = |(at, lanes): (u32, u32)| (0..lanes).map(move |i| at + 4 * i);
        Ok(Shape {
            base,
            stride,
            scalars: vectors.into_iter().flat_map(lanes).collect(),
        })
    }

    /// The layout of the struct with so many scalars, for a buffer that is only `array<u32>`.
    fn of_struct(module: &Module, scalars: usize) -> Option<Shape> {
        module.types.iter().find_map(|(ty, declared)| {
            let TypeInner::Struct { span, .. } = declared.inner else {
                return None;
            };
            let shape = Shape::of_element(module, ty, 0, span).ok()?;
            (shape.scalars.len() == scalars).then_some(shape)
        })
    }

    /// The index of word `i` of the case in the memory of the WGSL.
    fn at(&self, i: usize) -> usize {
        let (element, scalar) = (i / self.scalars.len(), i % self.scalars.len());
        (self.base + element as u32 * self.stride + self.scalars[scalar]) as usize / 4
    }
}

/// The locations of the inputs of an entry point, sorted.
fn locations(module: &Module, entry: &naga::EntryPoint) -> Vec<u32> {
    let mut out = Vec::new();
    let mut add = |binding: &Option<naga::Binding>| {
        if let Some(naga::Binding::Location { location, .. }) = binding {
            out.push(*location);
        }
    };
    for argument in &entry.function.arguments {
        add(&argument.binding);
        if let TypeInner::Struct { members, .. } = &module.types[argument.ty].inner {
            members.iter().for_each(|m| add(&m.binding));
        }
    }
    out.sort_unstable();
    out
}

/// The offset and the length of all vectors of a type in the order of the memory, without
/// padding. A scalar is a vector of one.
fn add_vectors(
    module: &Module,
    ty: naga::Handle<naga::Type>,
    at: u32,
    out: &mut Vec<(u32, u32)>,
) -> Result<(), String> {
    match &module.types[ty].inner {
        TypeInner::Scalar(_) | TypeInner::Atomic(_) => out.push((at, 1)),
        TypeInner::Vector { size, .. } => out.push((at, *size as u32)),
        TypeInner::Matrix { columns, rows, .. } => {
            let stride = if *rows as u32 == 2 { 8 } else { 16 };
            out.extend((0..*columns as u32).map(|i| (at + stride * i, *rows as u32)));
        }
        TypeInner::Array { base, size, stride } => {
            let naga::ArraySize::Constant(count) = size else {
                return Err("an array without a size inside an element".to_string());
            };
            for i in 0..count.get() {
                add_vectors(module, *base, at + i * stride, out)?;
            }
        }
        TypeInner::Struct { members, .. } => {
            for member in members {
                let name = member.name.as_deref().unwrap_or_default();
                if !name.contains("pad") {
                    add_vectors(module, member.ty, at + member.offset, out)?;
                }
            }
        }
        _ => return Err("an unknown type in a buffer".to_string()),
    }
    Ok(())
}

/// What one run binds. With `declared`, the data moves to the layout that the WGSL declares.
struct Plan {
    case: Case,
    program: Program,
    shapes: HashMap<String, Shape>,
}

impl Plan {
    fn new(
        case: &Case,
        shader: &Shader,
        pipeline: &Pipeline,
        wgsl: &str,
        constants: &Constants,
        declared: bool,
    ) -> Result<Plan, String> {
        let module = naga::front::wgsl::parse_str(wgsl).map_err(|e| e.to_string())?;
        let entry = coverage::entry_point(&module, shader).ok_or("no single entry point")?;
        let info = validate(&module)?;
        let used = info.get_entry_point(entry);
        let entry = &module.entry_points[entry];
        let names = registers(&case.hlsl);
        let own = |name: &Option<String>| {
            let name = name.as_deref()?;
            let same = |n: &str| n == name || n == name.trim_matches('_');
            names.iter().find(|(_, n)| same(n)).map(|(b, _)| *b)
        };
        let mut inputs = locations(&module, entry);
        if !pipeline.names {
            // The other pipelines number the inputs in the order of the source.
            inputs = (0..8).collect();
        }
        let mut plan = Plan {
            case: Case {
                uniforms: Vec::new(),
                ..case.clone()
            },
            program: Program {
                wgsl: wgsl.to_string(),
                entry: entry.name.clone(),
                semantics: (0..)
                    .zip(inputs)
                    .map(|(i, at)| (at, format!("TEXCOORD{i}")))
                    .collect(),
                ..Default::default()
            },
            shapes: HashMap::new(),
        };
        for (handle, global) in module.global_variables.iter() {
            let Some(at) = &global.binding else { continue };
            let mut register = at.binding;
            if pipeline.names {
                register = match (own(&global.name), case.samplers.first()) {
                    (Some(own), _) => own,
                    // CrossTL adds a sampler for each texture. Any one will do when it is not used.
                    (None, Some(any)) if used[handle].is_empty() => {
                        let at = (at.group, at.binding);
                        plan.program.names.insert(at, any.name.clone());
                        continue;
                    }
                    _ => return Err(format!("{:?} is not in the source", global.name)),
                };
            }
            if global.space == AddressSpace::Uniform {
                let (vectors, size) = constants.get(&register).ok_or("an unknown buffer")?;
                let mut places: Vec<u32> = vectors.keys().copied().collect();
                if declared {
                    let mut own = Vec::new();
                    add_vectors(&module, global.ty, 0, &mut own)?;
                    // A vector can be longer: `array<vec4<f32>, 3>` for `float a[3]`.
                    let fits =
                        |(own, vector): (&(u32, u32), &Vec<u32>)| own.1 as usize >= vector.len();
                    if own.len() != vectors.len() || !own.iter().zip(vectors.values()).all(fits) {
                        return Err("the constant buffer has other vectors".to_string());
                    }
                    places = own.into_iter().map(|(offset, _)| offset).collect();
                }
                let own = module.types[global.ty].inner.size(module.to_ctx());
                let words = places.iter().zip(vectors.values());
                let words = words.flat_map(|(place, vector)| {
                    (0..)
                        .zip(vector)
                        .map(move |(lane, word)| (place + 4 * lane, *word))
                });
                plan.uniform(at.group, at.binding, (*size).max(own), words);
                continue;
            }
            let name = names.get(&register);
            let name = name.ok_or(format!("binding {} is not in the source", at.binding))?;
            plan.program
                .names
                .insert((at.group, at.binding), name.clone());
            if declared && matches!(global.space, AddressSpace::Storage { .. }) {
                let mut shape = Shape::of(&module, global.ty)?;
                let scalars = case.find_buffer(name).map_or(1, |b| b.element.len());
                if shape.scalars.len() < scalars {
                    shape = Shape::of_struct(&module, scalars).unwrap_or(shape);
                }
                plan.shapes.insert(name.clone(), shape);
            }
        }
        for buffer in &mut plan.case.buffers {
            if let Some(shape) = plan.shapes.get(&buffer.name) {
                let elements = buffer.words.len().div_ceil(shape.scalars.len());
                let size = shape.base as usize + elements * shape.stride as usize;
                let words = std::mem::replace(&mut buffer.words, vec![0; size / 4]);
                for (i, word) in words.into_iter().enumerate() {
                    buffer.words[shape.at(i)] = word;
                }
            }
        }
        Ok(plan)
    }

    /// Binds a uniform buffer whose every word is a uniform of its own.
    fn uniform(
        &mut self,
        group: u32,
        binding: u32,
        size: u32,
        words: impl Iterator<Item = (u32, u32)>,
    ) {
        let mut leaves = Vec::new();
        for (offset, word) in words {
            let path = format!("b{binding}+{offset}");
            leaves.push(Leaf {
                path: path.clone(),
                offset,
                scalar: Scalar::U32,
                rows: 1,
                columns: 1,
                count: 1,
                array_stride: 0,
                vector_stride: 16,
                column_major: false,
                used: true,
                end: offset + 4,
            });
            self.case.uniforms.push(Uniform {
                name: path,
                scalar: Scalar::U32,
                words: vec![word],
            });
        }
        self.program.uniforms.push(UniformBuffer {
            group,
            binding,
            size: size.next_multiple_of(16),
            leaves,
        });
    }

    /// The outputs in the order of the case.
    fn back(&self, case: &Case, outputs: Vec<Tensor>) -> Result<Vec<Tensor>, String> {
        let move_back = |tensor: Tensor| match self.shapes.get(&tensor.name) {
            None => Ok(tensor),
            Some(shape) => {
                let count = case.find_buffer(&tensor.name)?.words.len();
                let words = (0..count).map(|i| tensor.words.get(shape.at(i)).copied());
                let words = words.collect::<Option<Vec<u32>>>();
                Ok(Tensor {
                    words: words.ok_or("the output is too short")?,
                    ..tensor
                })
            }
        };
        outputs.into_iter().map(move_back).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_register_is_a_binding() {
        let names = registers(
            "cbuffer C : register(b1) { float a; };\nTexture2D<float4> tex : register(t2);
             RWStructuredBuffer<uint> o : register(u0);",
        );
        let names: Vec<(u32, &str)> = names.iter().map(|(k, v)| (*k, v.as_str())).collect();
        assert_eq!(names, [(1, "C"), (102, "tex"), (500, "o")]);
    }

    #[test]
    fn the_listing_of_dxc_has_the_offsets() {
        let listing = "; cbuffer C\n; {\n;\n;   struct hostlayout.C\n;   {\n;\n;       float3 a;   ; Offset:    0\n\
            ;       column_major float2x3 m;    ; Offset:   16\n;       struct struct.S\n;       {\n;\n\
            ;           float w[2];     ; Offset:  64\n;\n;       } s;    ; Offset:  64\n;\n\
            ;   } C;       ; Offset:    0 Size:   84\n;\n; }\n";
        let (members, size) = members(listing, "C").unwrap();
        assert_eq!((members.len(), size), (3, 84));
        // m[1][2] is component 5 and the second word of the third column.
        assert_eq!(members[1].at(5), (16 + 32, 1));
        assert_eq!(
            (members[2].name.as_str(), members[2].at(1)),
            ("s.w", (80, 0))
        );
    }

    #[test]
    fn the_declared_layout_moves_the_words() {
        let wgsl = "struct S { a: vec3<f32>, b: f32, c: vec3<f32> }
            @group(0) @binding(500) var<storage, read_write> o: array<S>;
            @compute @workgroup_size(1) fn main() { o[0].b = 1.0; }";
        let module = naga::front::wgsl::parse_str(wgsl).unwrap();
        let ty = module.global_variables.iter().next().unwrap().1.ty;
        let shape = Shape::of(&module, ty).unwrap();
        // The WGSL has 32 bytes for each element, Direct3D has 28.
        assert_eq!((shape.at(3), shape.at(4), shape.at(7)), (3, 4, 8));
    }
}
