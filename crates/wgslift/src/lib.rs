//! wgslift translates HLSL shaders to WGSL, from Direct3D 9 to shader model 6.
//!
//! ```
//! let hlsl = "cbuffer Frame : register(b0) { float4 tint; };
//! float4 main(float2 uv : TEXCOORD0) : SV_Target { return float4(uv, 0, 1) * tint; }";
//!
//! let output = wgslift::translate("tint.hlsl", hlsl, Default::default())?;
//! println!("{}", output.wgsl);
//! assert_eq!(output.reflection.bindings[0].name, "Frame");
//! # Ok::<(), wgslift::Failed>(())
//! ```
//!
//! [`Options`] has the stage, the entry point, the macros, the `#include` files and the places
//! of the resources. [`Dialect`] says which HLSL compiler the shader is for:
//!
//! ```
//! use wgslift::{Bindings, Dialect, Options, RegisterShifts, Stage};
//!
//! let hlsl = "RWStructuredBuffer<uint> values : register(u0);
//! [numthreads(SIZE, 1, 1)] void fill(uint3 id : SV_DispatchThreadID) { values[id.x] = id.x; }";
//! let options = Options {
//!     stage: Stage::Compute,
//!     entry_point: "fill".to_string(),
//!     dialect: Dialect::d3d11(),
//!     defines: vec![("SIZE".to_string(), "8".to_string())],
//!     bindings: Bindings::Registers(RegisterShifts::default()),
//!     ..Default::default()
//! };
//! let output = wgslift::translate("fill.hlsl", hlsl, options)?;
//! assert_eq!(output.reflection.workgroup_size, Some([8, 1, 1]));
//! assert_eq!(output.reflection.bindings[0].binding, 400);
//! # Ok::<(), wgslift::Failed>(())
//! ```
//!
//! [`entry_points`] finds the entry points of a file and their stages. The
//! [guides](https://github.com/LargeModGames/wgslift/blob/main/docs/README.md) show the use with
//! wgpu, Bevy, a browser and a build script, and list where WGSL differs from HLSL.
//!
//! The feature `serde` gives the types in [`reflection`] `Serialize` and `Deserialize`.

mod bindings;
mod entry;
mod interface;
mod ir;
mod lower;
mod needs;
pub mod reflection;
mod sema;
#[cfg(test)]
mod tests;
mod types;
mod wgsl;

use std::collections::{HashMap, HashSet};
use std::fmt;

pub use bindings::{Bindings, RegisterShifts};
pub use entry::{EntryPoint, entry_points};
pub use reflection::Reflection;
/// The preprocessor, the parser and the syntax tree. The tree grows with the HLSL that wgslift
/// reads, so expect changes to it in each `0.x` release.
pub use wgslift_syntax as syntax;
use wgslift_syntax::{Diagnostic, IncludeResolver, Severity, SourceFile, SourceFiles};

/// The shader stage of the entry point.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum Stage {
    /// A pixel shader: a WGSL `@fragment` function.
    #[default]
    Fragment,
    /// A vertex shader: a WGSL `@vertex` function.
    Vertex,
    /// A compute shader: a WGSL `@compute` function.
    Compute,
}

impl Stage {
    fn hlsl_name(self) -> &'static str {
        match self {
            Stage::Fragment => "pixel",
            Stage::Vertex => "vertex",
            Stage::Compute => "compute",
        }
    }
}

/// What to do about WGSL's rule that derivatives and implicit-level sampling run
/// in uniform control flow. Old pixel shaders break the rule often.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum Uniformity {
    /// Print `diagnostic(off, derivative_uniformity);` at the top of the module.
    DirectiveOff,
    /// Print nothing: a validator that checks uniformity can reject the output.
    Keep,
}

/// Who reads the WGSL. The targets differ only in what is optional in WebGPU.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum Target {
    /// WGSL as the specification has it, for the browsers.
    #[default]
    WebGpu,
    /// WGSL for naga and wgpu. They have subgroup functions, but reject
    /// `enable subgroups;`.
    Naga,
}

/// Switches for the behaviour of older compilers.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct Dialect {
    /// `pow`, `log`, `log2`, `log10`, `sqrt` and `rsqrt` use the absolute value of
    /// their input, as the Direct3D 9 instructions do.
    pub abs_domain_math: bool,
    /// 0 times anything is 0, infinity and NaN included, in products, quotients,
    /// `dot`, `normalize` and `mul`, as Direct3D 9 hardware multiplies. A quotient
    /// is `a * rcp(b)`, as fxc compiles it.
    pub legacy_multiply: bool,
    /// `round` rounds halves up, `isnan` is false, `isfinite` is true, and `lit` and
    /// `frexp` work as fxc compiles them for shader model 3.
    pub legacy_intrinsics: bool,
    /// `&&`, `||` and `?:` evaluate only the operands that the result needs, as in
    /// HLSL 2021. Earlier versions evaluate all of them.
    pub short_circuit: bool,
    /// Global variables that the shader writes become private variables.
    pub writable_globals: bool,
    /// A variable that a `for` initializer declares stays visible after the loop.
    pub for_init_outer_scope: bool,
    /// Each `cbuffer` is a uniform buffer of its own, `$Globals` holds the globals that
    /// are not `static`, and every variable lies at its Direct3D 10 offset. Without
    /// this, all uniforms that the shader uses share one buffer at offsets of WGSL.
    pub constant_buffers: bool,
    /// Buffers hold a matrix without `row_major` or `column_major` by columns, as HLSL
    /// does. Without this, they hold it by rows.
    pub column_major: bool,
    /// The source is read as FXC reads it where DXC differs: the preprocessor, as
    /// [`syntax::Options::fxc`] says, and plain numbers. In FXC they have 32 bits, and
    /// `0x10` and `010` are `uint`. In DXC they have 64 bits and take the type of the
    /// other operand.
    pub fxc: bool,
    /// The uniformity policy.
    pub uniformity: Uniformity,
}

impl Dialect {
    /// Direct3D 9 shader models 2 and 3, as the FXC compiler of that time read them.
    pub fn d3d9_legacy() -> Dialect {
        Dialect {
            abs_domain_math: true,
            legacy_multiply: true,
            legacy_intrinsics: true,
            short_circuit: false,
            writable_globals: true,
            for_init_outer_scope: true,
            constant_buffers: false,
            column_major: false,
            fxc: true,
            uniformity: Uniformity::DirectiveOff,
        }
    }

    /// HLSL 2021 for shader model 6, as DXC reads it.
    pub fn modern() -> Dialect {
        Dialect {
            short_circuit: true,
            for_init_outer_scope: false,
            fxc: false,
            ..Dialect::d3d11()
        }
    }

    /// HLSL for shader models 4 and 5, as FXC reads it.
    pub fn d3d11() -> Dialect {
        Dialect {
            abs_domain_math: false,
            legacy_multiply: false,
            legacy_intrinsics: false,
            short_circuit: false,
            writable_globals: false,
            for_init_outer_scope: true,
            constant_buffers: true,
            column_major: true,
            fxc: true,
            uniformity: Uniformity::DirectiveOff,
        }
    }
}

impl Default for Dialect {
    /// [`Dialect::modern`].
    fn default() -> Dialect {
        Dialect::modern()
    }
}

/// Settings for one translation.
#[derive(Debug)]
pub struct Options<'a> {
    /// The stage of the entry point.
    pub stage: Stage,
    /// The HLSL name of the entry-point function.
    pub entry_point: String,
    /// How the source is read: by default as [`Dialect::modern`] says.
    pub dialect: Dialect,
    /// Macros defined before the source, as name and value.
    pub defines: Vec<(String, String)>,
    /// HLSL text that is preprocessed before the source, for macros the source
    /// uses. Its declarations are part of the program.
    pub prelude: Option<String>,
    /// Top-level declarations added only when the source uses the name and does not
    /// declare it: (name, HLSL text of the declaration).
    pub predeclare: Vec<(String, String)>,
    /// Finds `#include` files. Without one, every `#include` is an error.
    pub includes: Option<&'a mut dyn IncludeResolver>,
    /// The most loop passes one invocation of the entry point can make, summed over
    /// all loops. When the budget is spent, every loop exits. The loops that hold a barrier
    /// share a second budget of the same size. Use it for untrusted shaders: a loop that
    /// never ends can hang the GPU. A loop without a way out is an error also with a limit,
    /// as in fxc and dxc.
    pub loop_limit: Option<u32>,
    /// Who reads the WGSL.
    pub target: Target,
    /// The first bind group of the resources.
    pub group: u32,
    /// How the resources get their bindings.
    pub bindings: Bindings<'a>,
    /// The `@location` of semantics, for vertex outputs and pixel inputs, such as
    /// `("NORMAL", 3)`. The others take the first free ones, in the order of the
    /// declarations. In the dialect of Direct3D 9, `TEXCOORD0` takes 0 and `COLOR0` 8. A
    /// semantic that the shader does not have is ignored.
    pub locations: Vec<(String, u32)>,
    /// A read outside of a texture or a storage buffer gives 0, and a write there does
    /// nothing, as in Direct3D. Without the checks, WebGPU can read or write any other
    /// element of the same resource.
    pub bounds_checks: bool,
    /// A promise of the host: no component of a uniform, an input or a texel is a NaN or
    /// has a larger magnitude, such as 65504.0 for `f16` textures. Shaders of the
    /// Direct3D 9 dialect then run faster, because most products cannot be zero times
    /// infinity and need no `Dialect::legacy_multiply`. A product that is zero can be
    /// minus zero then.
    pub input_limit: Option<f32>,
    /// The formats of the `RWTexture` variables, by name. HLSL does not name the format,
    /// so the default is the one that holds a texel exactly, such as `rgba32float`. A name that
    /// the shader does not have is ignored, so several shaders can share the list.
    pub texture_formats: Vec<(String, reflection::TextureFormat)>,
}

impl Default for Options<'_> {
    fn default() -> Self {
        Options {
            stage: Stage::Fragment,
            entry_point: "main".to_string(),
            dialect: Dialect::default(),
            defines: Vec::new(),
            prelude: None,
            predeclare: Vec::new(),
            includes: None,
            loop_limit: None,
            target: Target::WebGpu,
            group: 0,
            bindings: Bindings::Packed,
            locations: Vec::new(),
            bounds_checks: true,
            input_limit: None,
            texture_formats: Vec::new(),
        }
    }
}

/// A successful translation.
#[derive(Debug, Clone)]
#[non_exhaustive]
pub struct Output {
    /// The WGSL module.
    pub wgsl: String,
    /// The bindings and entry-point interface of the module.
    pub reflection: Reflection,
    /// Warnings.
    pub diagnostics: Vec<Diagnostic>,
    /// The source files, for the spans in `diagnostics`. Text that is in no file has an entry
    /// too, such as `<define FOG>` and `<prelude>`.
    pub files: SourceFiles,
}

/// A failed translation: at least one diagnostic is an error. `Display` and `Debug` print
/// each message with its place.
#[derive(Clone)]
#[non_exhaustive]
pub struct Failed {
    /// Errors and warnings.
    pub diagnostics: Vec<Diagnostic>,
    /// The source files, for the spans in `diagnostics`. Text that is in no file has an entry
    /// too, such as `<define FOG>` and `<prelude>`.
    pub files: SourceFiles,
}

impl fmt::Display for Failed {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for d in &self.diagnostics {
            writeln!(f, "{}", d.display(&self.files))?;
        }
        Ok(())
    }
}

impl fmt::Debug for Failed {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(self, f)
    }
}

impl std::error::Error for Failed {}

/// Adds the macros that dxc defines for the stage and the shader model, here 6.0, where
/// the host does not define them.
fn define_stages(stage: Stage, defines: &mut Vec<(String, String)>) {
    let target = match stage {
        Stage::Fragment => "0",
        Stage::Vertex => "1",
        Stage::Compute => "5",
    };
    let macros = [
        ("__SHADER_STAGE_PIXEL", "0"),
        ("__SHADER_STAGE_VERTEX", "1"),
        ("__SHADER_STAGE_GEOMETRY", "2"),
        ("__SHADER_STAGE_HULL", "3"),
        ("__SHADER_STAGE_DOMAIN", "4"),
        ("__SHADER_STAGE_COMPUTE", "5"),
        ("__SHADER_STAGE_LIBRARY", "6"),
        ("__SHADER_STAGE_MESH", "13"),
        ("__SHADER_STAGE_AMPLIFICATION", "14"),
        ("__SHADER_TARGET_STAGE", target),
        ("__SHADER_TARGET_MAJOR", "6"),
        ("__SHADER_TARGET_MINOR", "0"),
    ];
    for (name, value) in macros {
        if defines.iter().all(|(n, _)| n != name) {
            defines.push((name.to_string(), value.to_string()));
        }
    }
}

/// The names in `predeclare` that the text of `files` holds, or the declaration of
/// another one of these names. All of them when a name can come from two pieces.
fn used_names<'a>(predeclare: &'a [(String, String)], files: &SourceFiles) -> HashSet<&'a str> {
    let declarations: HashMap<&str, &str> = predeclare.iter().map(|(n, d)| (&**n, &**d)).collect();
    let pieces = |f: &SourceFile| ["##", "\\\n", "\\\r"].iter().any(|p| f.text.contains(p));
    if files.iter().any(pieces) {
        return declarations.into_keys().collect();
    }
    let mut used = HashSet::new();
    let mut texts: Vec<&str> = files.iter().map(|f| &*f.text).collect();
    while let Some(text) = texts.pop() {
        for word in text.split(|c: char| !(c.is_ascii_alphanumeric() || c == '_')) {
            if let Some((name, declaration)) = declarations.get_key_value(word)
                && used.insert(*name)
            {
                texts.push(declaration);
            }
        }
    }
    used
}

/// Preprocesses and parses `text` for one stage.
fn parse(name: &str, text: &str, stage: Stage, options: &mut Options<'_>) -> syntax::Parsed {
    let mut defines = options.defines.clone();
    if !options.dialect.fxc {
        define_stages(stage, &mut defines);
    }
    let options = syntax::Options {
        defines,
        prelude: options.prelude.clone(),
        includes: match &mut options.includes {
            Some(resolver) => Some(&mut **resolver),
            None => None,
        },
        fxc: options.dialect.fxc,
    };
    syntax::parse(name, text, options)
}

/// Translates the HLSL source `text` to WGSL. `name` is the file name in
/// diagnostics.
///
/// # Errors
///
/// The shader has a mistake, or a part that WGSL or wgslift does not have. The second kind has
/// [`Diagnostic::unsupported`](syntax::Diagnostic::unsupported). [`Failed`] holds every message.
///
/// # Stack
///
/// Deep expressions need stack, and a stack overflow ends the process. In our tests 2 MiB, the
/// default of a Rust thread, was enough. The main thread of a Windows program has 1 MiB. For the
/// shaders of others, use `std::thread::Builder` with more: the command `wgslift` takes 64 MiB.
pub fn translate(name: &str, text: &str, mut options: Options<'_>) -> Result<Output, Failed> {
    let parsed = parse(name, text, options.stage, &mut options);
    let Options {
        stage,
        entry_point,
        dialect,
        predeclare,
        loop_limit,
        target,
        group,
        bindings: policy,
        locations,
        bounds_checks,
        input_limit,
        texture_formats,
        ..
    } = options;
    let mut files = parsed.files;
    let mut diagnostics = parsed.diagnostics;
    let mut units = vec![parsed.unit];
    let declared: HashSet<String> = sema::top_level_names(&units[0])
        .into_iter()
        .map(str::to_owned)
        .collect();
    let used = used_names(&predeclare, &files);
    for (decl_name, decl) in &predeclare {
        if declared.contains(decl_name.as_str()) || !used.contains(decl_name.as_str()) {
            continue;
        }
        let (unit, extra) = wgslift_syntax::parse_into(
            &mut files,
            &format!("<predeclared {decl_name}>"),
            decl,
            wgslift_syntax::Options {
                fxc: dialect.fxc,
                ..Default::default()
            },
        );
        for d in extra {
            let message = format!("in the predeclared `{decl_name}`: {}", d.message);
            diagnostics.push(match d.unsupported {
                true => Diagnostic::unsupported(d.span, message),
                false => Diagnostic::error(d.span, message),
            });
        }
        units.push(unit);
    }
    let failed = |diagnostics: Vec<Diagnostic>, files: SourceFiles| Failed { diagnostics, files };
    if diagnostics.iter().any(|d| d.severity == Severity::Error) {
        return Err(failed(diagnostics, files));
    }
    let settings = sema::Settings {
        stage,
        locations: &locations,
        entry_point: &entry_point,
        dialect: &dialect,
        input_limit,
    };
    let Some(module) = sema::analyze(units, &settings, &mut diagnostics) else {
        return Err(failed(diagnostics, files));
    };
    if diagnostics.iter().any(|d| d.severity == Severity::Error) {
        return Err(failed(diagnostics, files));
    }
    let options = lower::LowerOptions {
        group,
        bounds_checks,
        nan_differs: dialect.constant_buffers,
        dxc: !dialect.fxc,
        formats: texture_formats,
    };
    let (mut module, mut bindings) = lower::lower(module, options, &mut diagnostics);
    bindings::assign(
        &mut module.globals,
        &mut bindings,
        group,
        policy,
        &mut diagnostics,
    );
    wgsl::check_nesting(&module, &mut diagnostics);
    if diagnostics.iter().any(|d| d.severity == Severity::Error) {
        return Err(failed(diagnostics, files));
    }
    let features = needs::features(&module, &bindings);
    let print_options = wgsl::PrintOptions {
        stage,
        uniformity: dialect.uniformity,
        loop_limit,
        features: &features,
        target,
    };
    let index = Some(interface::Builtin::SubgroupInvocationId);
    if print_options.counts_lanes(&module)
        && let Some(global) = module.globals.iter().find(|g| g.builtin == index)
    {
        diagnostics.push(Diagnostic::warning(
            global.span,
            "naga has no lane index for this `numthreads`: this counts the lanes that start, \
             which is the same when the wave is full",
        ));
    }
    if target == Target::WebGpu
        && let Some(f) = needs::large_value(&module)
    {
        let message = format!(
            "`{}` has a variable of more than 32 KiB, copies a value of this size, or reads \
             such a constant with a computed index; Chrome rejects that",
            f.name
        );
        diagnostics.push(Diagnostic::warning(f.span, message));
    }
    let printed = wgsl::print(&module, &print_options);
    let limits = needs::limits(&module, stage, &bindings, &printed.inputs, &printed.outputs);
    Ok(Output {
        wgsl: printed.wgsl,
        reflection: Reflection {
            entry_point: printed.entry_point,
            bindings,
            inputs: printed.inputs,
            outputs: printed.outputs,
            workgroup_size: module.workgroup_size,
            features,
            limits,
        },
        diagnostics,
        files,
    })
}
