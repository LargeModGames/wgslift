//! The `//!` lines at the top of a case file. The README describes the format.

use std::path::Path;

use crate::case::{
    Address, Buffer, Case, Compare, Content, Dialect, Dim, Format, Input, NanRule, Ramp, Reference,
    Sampler, Scalar, Stage, Texture, Tolerance, Uniform, Vertex, Wgsl,
};
use crate::data::{Rng, special, special_count};
use crate::report::Target;

type Result<T> = std::result::Result<T, String>;

/// Reads a case file. A `wgsl` directive names a file next to it.
pub fn load(path: &Path, name: &str) -> Result<Case> {
    let read = |p: &Path| {
        std::fs::read_to_string(p).map_err(|e| format!("cannot read {}: {e}", p.display()))
    };
    let folder = path.parent().unwrap_or(Path::new("."));
    parse(name, &read(path)?, &|file| read(&folder.join(file)))
}

/// Parses the text of a case file. `read` returns the text of another file.
pub fn parse(name: &str, text: &str, read: &dyn Fn(&str) -> Result<String>) -> Result<Case> {
    let mut lines = Vec::new();
    for (number, line) in text.lines().enumerate() {
        if let Some(line) = line.trim().strip_prefix("//!") {
            let line = line.trim();
            if !line.is_empty() && !line.starts_with('#') {
                let (key, rest) = line.split_once(char::is_whitespace).unwrap_or((line, ""));
                lines.push((number + 1, key, rest.trim()));
            }
        }
    }
    let dialect = match lines.iter().find(|l| l.1 == "dialect") {
        None | Some((.., "modern")) => Dialect::Modern,
        Some((.., "d3d9")) => Dialect::D3d9,
        Some((line, _, other)) => return Err(format!("line {line}: unknown dialect `{other}`")),
    };
    let mut case = Case::pixel(name, text, dialect, 0, 0);
    for (line, key, rest) in lines {
        apply(&mut case, key, rest, read).map_err(|e| format!("line {line}: {key}: {e}"))?;
    }
    if matches!(case.stage, Stage::Pixel { width: 0, .. }) {
        return Err("no `//! pixel` or `//! compute` line".to_string());
    }
    case.validate()?;
    Ok(case)
}

fn apply(
    case: &mut Case,
    key: &str,
    rest: &str,
    read: &dyn Fn(&str) -> Result<String>,
) -> Result<()> {
    let words = || rest.split_whitespace();
    match key {
        "dialect" => {}
        "pixel" => {
            let mut words = words();
            let size = sizes(words.next().ok_or("needs a size such as 16x16")?)?;
            let &[width, height] = size.as_slice() else {
                return Err("needs a size such as 16x16".to_string());
            };
            let targets = words.next().map_or(Ok(1), |w| option(w, "targets"))?;
            case.stage = Stage::Pixel {
                width,
                height,
                targets,
            };
        }
        "compute" => {
            let mut groups = [1; 3];
            for (i, word) in words().enumerate() {
                *groups.get_mut(i).ok_or("needs up to three counts")? = number(word)?;
            }
            case.stage = Stage::Compute { groups };
        }
        "entry" => case.entry = rest.to_string(),
        "vertex" => {
            let mut words = words();
            case.vertex = Some(Vertex {
                entry: words.next().ok_or("needs an entry point")?.to_string(),
                vertices: number(words.next().ok_or("needs a number of vertices")?)?,
                instances: words.next().map_or(Ok(1), |w| option(w, "instances"))?,
                attributes: Vec::new(),
            });
        }
        "attribute" => {
            let vertex = case.vertex.as_mut().ok_or("needs a `vertex` line first")?;
            vertex.attributes.push(buffer(rest, false)?);
        }
        "hlsl" => case.hlsl_version = rest.to_string(),
        "model" => {
            let minor = rest.strip_prefix("6_").ok_or("needs a model such as 6_6")?;
            case.model = number(minor)?;
        }
        "reference" => {
            case.references = words().map(reference).collect::<Result<_>>()?;
        }
        "define" => {
            let (name, value) = rest.split_once('=').unwrap_or((rest, "1"));
            case.defines.push((name.to_string(), value.to_string()));
        }
        "fxc" => case.fxc.extend(words().map(str::to_string)),
        "dxc" => case.dxc.extend(words().map(str::to_string)),
        "loops" => case.loop_limit = number(rest)?,
        "wgsl" => {
            let (file, entry) = rest.split_once(' ').unwrap_or((rest, "main"));
            case.wgsl = Some(Wgsl {
                text: read(file)?,
                entry: entry.trim().to_string(),
            });
        }
        "uniform" => case.uniforms.push(uniform(rest)?),
        "buffer" => case.buffers.push(buffer(rest, false)?),
        "output" => case.buffers.push(buffer(rest, true)?),
        "texture" => case.textures.push(texture(rest, false)?),
        "image" => case.textures.push(texture(rest, true)?),
        "sampler" => case.samplers.push(sampler(rest)?),
        "input" => {
            let (semantic, value) = named(rest)?;
            let mut ramps = [
                Ramp::Const(0.0),
                Ramp::Const(0.0),
                Ramp::Const(0.0),
                Ramp::Const(1.0),
            ];
            for (i, item) in items(value).into_iter().enumerate() {
                *ramps.get_mut(i).ok_or("has up to four components")? = ramp(item)?;
            }
            case.inputs.push(Input {
                semantic: semantic.to_string(),
                value: ramps,
            });
        }
        "tolerance" => match named(rest) {
            Ok((name, value)) => {
                case.tolerances.push((name.to_string(), tolerance(value)?));
            }
            Err(_) => case.tolerance = tolerance(rest)?,
        },
        _ => return Err("unknown directive".to_string()),
    }
    Ok(())
}

/// Splits `name: value`.
fn named(text: &str) -> Result<(&str, &str)> {
    let (name, value) = text.split_once(':').ok_or("needs `name: value`")?;
    Ok((name.trim(), value.trim()))
}

fn number<T: std::str::FromStr>(text: &str) -> Result<T> {
    text.trim()
        .parse()
        .map_err(|_| format!("`{text}` is not a number"))
}

/// The value of `name=value`.
fn option<T: std::str::FromStr>(text: &str, name: &str) -> Result<T> {
    match text.split_once('=') {
        Some((n, value)) if n == name => number(value),
        _ => Err(format!("expected `{name}=...`, found `{text}`")),
    }
}

/// `4x8x2` as its numbers.
fn sizes(text: &str) -> Result<Vec<u32>> {
    text.split('x').map(number).collect()
}

/// Splits at whitespace outside parentheses.
fn items(text: &str) -> Vec<&str> {
    let mut depth = 0;
    text.split(|c: char| {
        match c {
            '(' => depth += 1,
            ')' => depth -= 1,
            _ => {}
        }
        depth == 0 && c.is_whitespace()
    })
    .filter(|item| !item.is_empty())
    .collect()
}

/// Splits `name(a, b)` into the name and its arguments.
fn call(text: &str) -> Result<(&str, Vec<&str>)> {
    match text.split_once('(') {
        None => Ok((text, Vec::new())),
        Some((name, rest)) => {
            let args = rest.strip_suffix(')').ok_or("a `)` is missing")?;
            Ok((name, args.split(',').map(str::trim).collect()))
        }
    }
}

/// The references in a list with commas.
pub fn parse_references(text: &str) -> Result<Vec<Reference>> {
    text.split(',').map(reference).collect()
}

fn reference(text: &str) -> Result<Reference> {
    match text {
        "d3d9" => Ok(Reference::D3d9),
        "d3d11" => Ok(Reference::D3d11),
        "d3d12" => Ok(Reference::D3d12),
        _ => Err(format!("unknown reference `{text}`")),
    }
}

/// The scalar and the component count of `float`, `int3`, `float3x4` and so on.
fn numeric(text: &str) -> Result<(Scalar, usize)> {
    let bad = || format!("unknown type `{text}`");
    let (scalar, shape) = [
        ("float", Scalar::F32),
        ("uint", Scalar::U32),
        ("int", Scalar::I32),
        ("bool", Scalar::Bool),
    ]
    .into_iter()
    .find_map(|(name, s)| Some((s, text.strip_prefix(name)?)))
    .ok_or_else(bad)?;
    if shape.is_empty() {
        return Ok((scalar, 1));
    }
    let shape = sizes(shape).map_err(|_| bad())?;
    if shape.len() > 2 || shape.iter().any(|n| !(1..=4).contains(n)) {
        return Err(bad());
    }
    Ok((scalar, shape.iter().product::<u32>() as usize))
}

/// Splits `type[n]` into the type and the length.
fn array(text: &str) -> Result<(&str, Option<usize>)> {
    match text.split_once('[') {
        None => Ok((text, None)),
        Some((ty, rest)) => {
            let len = rest.strip_suffix(']').ok_or("a `]` is missing")?;
            Ok((ty.trim(), Some(number(len)?)))
        }
    }
}

/// Splits `name: type = values`.
fn declaration(text: &str) -> Result<(&str, &str, &str)> {
    let (name, rest) = named(text)?;
    let (ty, values) = rest.split_once('=').ok_or("needs `= values`")?;
    Ok((name, ty.trim(), values.trim()))
}

fn uniform(text: &str) -> Result<Uniform> {
    let (name, ty, values) = declaration(text)?;
    let (ty, len) = array(ty)?;
    let (scalar, components) = numeric(ty)?;
    Ok(Uniform {
        name: name.to_string(),
        scalar,
        words: fill(values, &[scalar], components * len.unwrap_or(1))?,
    })
}

fn buffer(text: &str, output: bool) -> Result<Buffer> {
    let (name, ty, values) = declaration(text)?;
    let (ty, len) = array(ty)?;
    let len = len.ok_or("needs a length such as float[16]")?;
    let mut element = Vec::new();
    let fields = match ty.strip_prefix('{') {
        Some(fields) => fields.strip_suffix('}').ok_or("a `}` is missing")?,
        None => ty,
    };
    for field in fields.split(',') {
        let (scalar, components) = numeric(field.trim())?;
        element.extend(std::iter::repeat_n(scalar, components));
    }
    let count = element.len() * len;
    if count > 1 << 20 {
        return Err("is larger than 4 MiB".to_string());
    }
    Ok(Buffer {
        name: name.to_string(),
        words: fill(values, &element, count)?,
        element,
        output,
    })
}

/// The word that a literal of a type stands for. A hex literal is the bits.
fn literal(text: &str, scalar: Scalar) -> Result<u32> {
    let bad = || format!("`{text}` is not a value");
    if let Some(hex) = text.strip_prefix("0x") {
        return u32::from_str_radix(hex, 16).map_err(|_| bad());
    }
    match scalar {
        Scalar::F32 => text.parse().map(f32::to_bits).map_err(|_| bad()),
        Scalar::I32 => text.parse().map(i32::cast_unsigned).map_err(|_| bad()),
        Scalar::U32 => text.parse().map_err(|_| bad()),
        Scalar::Bool => match text {
            "true" | "1" => Ok(1),
            "false" | "0" => Ok(0),
            _ => Err(bad()),
        },
    }
}

/// `count` words from a generator, or from a list of literals that repeats.
fn fill(text: &str, element: &[Scalar], count: usize) -> Result<Vec<u32>> {
    let items = items(text);
    let scalar = |i: usize| element[i % element.len()];
    let &[only] = items.as_slice() else {
        if items.is_empty() || items.len() > count {
            return Err(format!("{} values for {count} components", items.len()));
        }
        return (0..count)
            .map(|i| literal(items[i % items.len()], scalar(i)))
            .collect();
    };
    let (name, args) = call(only)?;
    let arg = |i: usize, default: f64| args.get(i).map_or(Ok(default), |a| number(a));
    match name {
        "random" => {
            let mut rng = Rng::new(number(args.first().ok_or("random needs a seed")?)?);
            let (low, high) = (arg(1, 0.0)?, arg(2, 1.0)?);
            Ok((0..count)
                .map(|i| rng.scalar(scalar(i), low, high))
                .collect())
        }
        "bits" => {
            let mut rng = Rng::new(number(args.first().ok_or("bits needs a seed")?)?);
            Ok((0..count).map(|_| rng.word()).collect())
        }
        "special" => Ok((0..count).map(|i| special(scalar(i), i)).collect()),
        "special_outer" => Ok((0..count)
            .map(|i| special(scalar(i), i / special_count(scalar(i))))
            .collect()),
        "index" => {
            let (start, step) = (arg(0, 0.0)?, arg(1, 1.0)?);
            Ok((0..count)
                .map(|i| {
                    let value = start + step * i as f64;
                    match scalar(i) {
                        Scalar::F32 => (value as f32).to_bits(),
                        _ => (value as i64 & 0xffff_ffff) as u32,
                    }
                })
                .collect())
        }
        _ => (0..count).map(|i| literal(only, scalar(i))).collect(),
    }
}

fn texture(text: &str, output: bool) -> Result<Texture> {
    let (name, rest) = named(text)?;
    let (ty, content) = rest.rsplit_once(" = ").ok_or("needs ` = content`")?;
    let mut words = ty.split_whitespace();
    let mut next = |what: &str| words.next().ok_or(format!("needs {what}"));
    let dim = match next("a dimension")? {
        "1d" => Dim::D1,
        "2d" => Dim::D2,
        "3d" => Dim::D3,
        "cube" => Dim::Cube,
        "2darray" => Dim::D2Array,
        other => return Err(format!("unknown dimension `{other}`")),
    };
    let mut size = [1; 3];
    for (i, side) in sizes(next("a size")?)?.into_iter().enumerate() {
        *size.get_mut(i).ok_or("has up to three sides")? = side;
    }
    if dim == Dim::Cube {
        size[1] = size[0];
    }
    let format = match next("a format")? {
        "rgba8" => Format::Rgba8,
        "rgba16f" => Format::Rgba16f,
        "rgba32f" => Format::Rgba32f,
        "rg32f" => Format::Rg32f,
        "r32f" => Format::R32f,
        "rgba32u" => Format::Rgba32u,
        "rgba32i" => Format::Rgba32i,
        "r32u" => Format::R32u,
        "r32i" => Format::R32i,
        "depth32f" => Format::Depth32f,
        other => return Err(format!("unknown format `{other}`")),
    };
    let mips = words.next().map_or(Ok(1), |w| option(w, "mips"))?;
    let (kind, args) = call(content.trim())?;
    let arg = |i: usize| number::<f32>(args.get(i).ok_or("needs more arguments")?);
    let content = match (kind, args.len()) {
        ("noise", 1) => Content::Noise(number(args[0])?),
        ("range", 3) => Content::Range(number(args[0])?, arg(1)?, arg(2)?),
        ("gradient", 0) => Content::Gradient,
        ("checker", 0) => Content::Checker,
        ("special", 0) => Content::Special,
        ("solid", 4) => Content::Solid([arg(0)?, arg(1)?, arg(2)?, arg(3)?]),
        _ => return Err(format!("unknown content `{content}`")),
    };
    Ok(Texture {
        name: name.to_string(),
        dim,
        size,
        mips,
        format,
        content,
        output,
    })
}

fn sampler(text: &str) -> Result<Sampler> {
    let (name, rest) = named(text)?;
    let mut sampler = Sampler {
        name: name.to_string(),
        linear: true,
        address: Address::Clamp,
        compare: None,
    };
    for word in rest.split_whitespace() {
        match word {
            "linear" => sampler.linear = true,
            "point" => sampler.linear = false,
            "wrap" => sampler.address = Address::Wrap,
            "clamp" => sampler.address = Address::Clamp,
            "mirror" => sampler.address = Address::Mirror,
            "less" => sampler.compare = Some(Compare::Less),
            "less_equal" => sampler.compare = Some(Compare::LessEqual),
            "greater" => sampler.compare = Some(Compare::Greater),
            "greater_equal" => sampler.compare = Some(Compare::GreaterEqual),
            other => return Err(format!("unknown sampler state `{other}`")),
        }
    }
    Ok(sampler)
}

fn ramp(text: &str) -> Result<Ramp> {
    let (name, args) = call(text)?;
    match (name, args.as_slice()) {
        ("u", [a, b]) => Ok(Ramp::U(number(a)?, number(b)?)),
        ("v", [a, b]) => Ok(Ramp::V(number(a)?, number(b)?)),
        (_, []) => Ok(Ramp::Const(number(name)?)),
        _ => Err(format!("unknown input value `{text}`")),
    }
}

fn tolerance(text: &str) -> Result<Tolerance> {
    let mut tolerance = Tolerance::EXACT;
    for word in text.split_whitespace() {
        match word.split_once('=') {
            None if word == "exact" => {}
            Some(("ulp", v)) => tolerance.ulp = Some(number(v)?),
            Some(("abs", v)) => tolerance.abs = Some(number(v)?),
            Some(("rel", v)) => tolerance.rel = Some(number(v)?),
            Some(("nan", "equal")) => tolerance.nan = NanRule::Equal,
            Some(("nan", "bits")) => tolerance.nan = NanRule::Bits,
            Some(("nan", "ignore")) => tolerance.nan = NanRule::Ignore,
            _ => return Err(format!("unknown tolerance `{word}`")),
        }
    }
    Ok(tolerance)
}

/// The text of a case file. It has the directives that a generated program needs.
pub fn write(case: &Case) -> String {
    let mut lines = Vec::new();
    match case.dialect {
        Dialect::D3d9 => lines.push("dialect d3d9".to_string()),
        Dialect::Modern => lines.push(format!("hlsl {}", case.hlsl_version)),
    }
    lines.push(match case.stage {
        Stage::Pixel { width, height, .. } => format!("pixel {width}x{height}"),
        Stage::Compute { groups: [x, y, z] } => format!("compute {x} {y} {z}"),
    });
    let references = case.references.iter().map(|r| Target::Reference(*r));
    let references: Vec<String> = references.map(|r| r.to_string()).collect();
    lines.push(format!("reference {}", references.join(" ")));
    for u in &case.uniforms {
        let ty = match u.scalar {
            Scalar::F32 => "float",
            Scalar::I32 => "int",
            Scalar::U32 => "uint",
            Scalar::Bool => "bool",
        };
        let values: Vec<String> = u.words.iter().map(|w| value(u.scalar, *w)).collect();
        let (n, values) = (values.len(), values.join(" "));
        lines.push(format!("uniform {}: {ty}[{n}] = {values}", u.name));
    }
    for b in case.buffers.iter().filter(|b| b.output) {
        let (size, n) = (b.element.len(), b.words.len() / b.element.len());
        lines.push(format!("output {}: float{size}[{n}] = 0", b.name));
    }
    for t in &case.textures {
        let ([w, h, _], mips) = (t.size, t.mips);
        let content = match t.content {
            Content::Checker => "checker",
            _ => "gradient",
        };
        let name = &t.name;
        lines.push(format!(
            "texture {name}: 2d {w}x{h} rgba32f mips={mips} = {content}"
        ));
    }
    for s in &case.samplers {
        lines.push(format!("sampler {}: point wrap", s.name));
    }
    for input in &case.inputs {
        let ramps = input.value.map(|ramp| match ramp {
            Ramp::Const(v) => format!("{v}"),
            Ramp::U(a, b) => format!("u({a},{b})"),
            Ramp::V(a, b) => format!("v({a},{b})"),
        });
        lines.push(format!("input {}: {}", input.semantic, ramps.join(" ")));
    }
    if case.tolerance != Tolerance::EXACT {
        let ulp = case.tolerance.ulp.map(|v| format!(" ulp={v}"));
        let abs = case.tolerance.abs.map(|v| format!(" abs={v}"));
        let words = [ulp, abs].map(Option::unwrap_or_default).concat();
        lines.push(format!("tolerance{words}"));
    }
    let header = lines.iter().map(|line| format!("//! {line}\n"));
    header.collect::<String>() + &case.hlsl
}

/// A literal that `literal` reads.
fn value(scalar: Scalar, word: u32) -> String {
    match scalar {
        Scalar::F32 if f32::from_bits(word).is_finite() => format!("{}", f32::from_bits(word)),
        Scalar::F32 => format!("0x{word:08x}"),
        Scalar::I32 => word.cast_signed().to_string(),
        Scalar::U32 | Scalar::Bool => word.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::case::DEFAULT_INPUT;

    fn case(text: &str) -> Result<Case> {
        parse("test", text, &|file| Ok(format!("// {file}")))
    }

    #[test]
    fn a_generated_case_keeps_its_meaning_in_a_file() {
        use crate::tree::Target::{Compute, D3d9, Hlsl2018, Hlsl2021};
        for seed in 0..80 {
            let target = [D3d9, Hlsl2018, Hlsl2021, Compute][seed as usize % 4];
            let program = crate::generate::generate(seed, target, seed % 8 > 3);
            let mut expected = crate::print::case(&program, "test");
            expected.hlsl = write(&expected);
            assert_eq!(case(&expected.hlsl), Ok(expected));
        }
    }

    fn error(text: &str) -> String {
        case(text).expect_err("the case is wrong")
    }

    #[test]
    fn a_full_header_parses() {
        let case = case(
            "//! compute 4 2\n\
             //! # a comment\n\
             //! entry cs\n\
             //! hlsl 2018\n\
             //! model 6_6\n\
             //! reference d3d12\n\
             //! define N=8\n\
             //! uniform m: float2x3 = 1 2 3 4 5 6\n\
             //! uniform k: int[3] = -1\n\
             //! buffer a: {float3, uint}[2] = random(1, -4, 4)\n\
             //! output o: float4[8] = 0\n\
             //! texture t: cube 8 rgba8 mips=2 = range(5, -1, 1)\n\
             //! sampler s: point mirror less\n\
             //! tolerance ulp=4 abs=1e-5 nan=ignore\n\
             //! tolerance o: exact\n\
             //! wgsl hand.wgsl cs_main\n\
             [numthreads(1,1,1)] void cs() {}",
        )
        .expect("the case is right");
        assert_eq!(case.stage, Stage::Compute { groups: [4, 2, 1] });
        assert_eq!((case.entry.as_str(), case.model), ("cs", 6));
        assert_eq!(case.references, [Reference::D3d12]);
        assert_eq!(case.uniforms[0].words[5], 6f32.to_bits());
        assert_eq!(case.uniforms[1].words, [u32::MAX; 3]);
        assert_eq!(case.buffers[0].words.len(), 8);
        assert!(!case.buffers[0].output && case.buffers[1].output);
        assert_eq!(case.textures[0].size, [8, 8, 1]);
        assert_eq!(case.textures[0].content, Content::Range(5, -1.0, 1.0));
        assert_eq!(case.samplers[0].compare, Some(Compare::Less));
        assert_eq!(case.tolerance_of("o"), Tolerance::EXACT);
        assert_eq!(case.tolerance_of("p").ulp, Some(4));
        let wgsl = case.wgsl.expect("the case has WGSL");
        assert_eq!(
            (wgsl.text.as_str(), wgsl.entry.as_str()),
            ("// hand.wgsl", "cs_main")
        );
    }

    #[test]
    fn a_pixel_case_has_targets_and_inputs() {
        let case = case(
            "//! dialect d3d9\n//! pixel 16x8 targets=2\n//! input TEXCOORD1: u(-1, 1) 3 v(2,4)",
        )
        .expect("the case is right");
        assert_eq!(
            case.stage,
            Stage::Pixel {
                width: 16,
                height: 8,
                targets: 2
            }
        );
        assert_eq!(case.references, [Reference::D3d9]);
        let value = case.input("texcoord1").map(|r| r.at(0.25, 0.5));
        assert_eq!(value, [-0.5, 3.0, 3.0, 1.0]);
        assert_eq!(case.input("COLOR0")[0], Ramp::U(0.0, 1.0));
    }

    #[test]
    fn an_input_without_a_number_is_the_first_one() {
        let header = "//! pixel 4x4\n//! input NORMAL0: 3\n//! input TANGENT: 4\n";
        let case = case(&format!("{header}//! input TEXCOORD10: 5")).expect("the case is right");
        assert_ne!(case.input("NORMAL"), DEFAULT_INPUT);
        assert_ne!(case.input("TANGENT0"), DEFAULT_INPUT);
        assert_eq!(case.input("TEXCOORD1"), DEFAULT_INPUT);
    }

    #[test]
    fn a_vertex_shader_has_a_draw_and_attributes() {
        let header = "//! pixel 8x8\n//! vertex vs 3 instances=2\n";
        let more = "//! attribute UV1: float2[3] = 0 1\n//! attribute POSITION0: float[3] = 0";
        let vertex = case(&format!("{header}{more}"))
            .expect("the case is right")
            .vertex
            .expect("a vertex shader");
        assert_eq!(
            (vertex.entry.as_str(), vertex.vertices, vertex.instances),
            ("vs", 3, 2)
        );
        assert_eq!(vertex.attribute("uv1").expect("a buffer").words.len(), 6);
        assert!(vertex.attribute("UV0").is_err());
        assert_eq!(vertex.attribute("POSITION"), vertex.attribute("POSITION0"));
        assert!(case(&format!("{header}//! attribute UV1: float2[2] = 0 1")).is_err());
        assert!(case("//! compute 1\n//! vertex vs 3").is_err());
    }

    #[test]
    fn literals_keep_float_bits() {
        let case = case(
            "//! compute 1\n//! uniform a: float4 = 0x7fc00001 inf -0.0 nan\n\
             //! uniform b: bool2 = true false",
        )
        .expect("the case is right");
        assert_eq!(
            case.uniforms[0].words[..3],
            [0x7fc0_0001, 0x7f80_0000, 0x8000_0000]
        );
        assert!(f32::from_bits(case.uniforms[0].words[3]).is_nan());
        assert_eq!(case.uniforms[1].words, [1, 0]);
    }

    #[test]
    fn special_and_special_outer_cover_every_pair() {
        let count = special_count(Scalar::F32);
        let all = count * count;
        let a = fill("special", &[Scalar::F32], all).expect("a generator");
        let b = fill("special_outer", &[Scalar::F32], all).expect("a generator");
        let pairs: std::collections::HashSet<_> = a.into_iter().zip(b).collect();
        assert_eq!(pairs.len(), all);
    }

    #[test]
    fn mistakes_name_the_line() {
        assert_eq!(
            error("//! compute 1\n//! texturs t"),
            "line 2: texturs: unknown directive"
        );
        assert!(error("float x;").contains("no `//! pixel`"));
        assert!(error("//! compute 1\n//! uniform a: float2 = 1 2 3").contains("3 values"));
        assert!(error("//! compute 1\n//! uniform a: float5 = 1").contains("unknown type"));
        assert!(error("//! compute 100 100 100").contains("thread groups"));
        assert!(
            error("//! compute 1\n//! texture t: 2d 4x4 rgba8 mips=4 = checker").contains("mip")
        );
    }
}
