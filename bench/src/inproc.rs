//! The compilers that run inside this process. Each one reads the source file, compiles it
//! with the flags of `tools.toml` and gives the text (or the SPIR-V) in memory.

use std::ffi::{CStr, CString, c_char, c_int, c_void};
use std::path::{Path, PathBuf};

use windows::Win32::Graphics::Direct3D::Dxc::{
    CLSID_DxcCompiler, CLSID_DxcUtils, DXC_OUT_OBJECT, DxcBuffer, DxcCreateInstanceProc, IDxcBlob,
    IDxcCompiler3, IDxcIncludeHandler, IDxcResult, IDxcUtils,
};
use windows::Win32::System::LibraryLoader::{
    GetProcAddress, LOAD_WITH_ALTERED_SEARCH_PATH, LoadLibraryExW,
};
use windows::core::{HSTRING, Interface, PCSTR, PCWSTR, s};

use crate::shaders::Shader;
use crate::tools::{Command, Files, Tools};

/// One compiler and one of its configurations.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Kind {
    Wgslift,
    /// The naga program validates what it writes, so this does too.
    WgsliftNaga,
    Slang,
    /// Only the first half of a pipeline: DXC to SPIR-V.
    DxcO3,
    DxcOd,
    /// Without the validation of the SPIR-V.
    DxcOdVd,
    DxcNaga,
}

impl Kind {
    pub const ALL: [Kind; 7] = [
        Kind::Wgslift,
        Kind::WgsliftNaga,
        Kind::Slang,
        Kind::DxcO3,
        Kind::DxcOd,
        Kind::DxcOdVd,
        Kind::DxcNaga,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Kind::Wgslift => "wgslift",
            Kind::WgsliftNaga => "wgslift + naga validation",
            Kind::Slang => "Slang",
            Kind::DxcO3 => "DXC -O3 (SPIR-V only)",
            Kind::DxcOd => "DXC -Od (SPIR-V only)",
            Kind::DxcOdVd => "DXC -Od -Vd (SPIR-V only)",
            Kind::DxcNaga => "DXC + naga",
        }
    }

    /// The pipeline of `tools.toml` whose first command has the flags.
    pub fn pipeline(self) -> &'static str {
        match self {
            Kind::Wgslift | Kind::WgsliftNaga => "wgslift",
            Kind::Slang => "slang",
            _ => "dxc-naga",
        }
    }

    /// The output is WGSL.
    pub fn is_whole(self) -> bool {
        !matches!(self, Kind::DxcO3 | Kind::DxcOd | Kind::DxcOdVd)
    }
}

/// A compiler that is ready to run many shaders on one thread.
pub enum Compiler {
    Wgslift { naga: bool },
    Slang(Slang),
    Dxc { dxc: Dxc, naga: bool },
}

/// The arguments for one shader, made before the clock starts.
pub struct Job {
    shader: Shader,
    words: Vec<HSTRING>,
    bytes: Vec<CString>,
}

impl Job {
    pub fn new(tools: &Tools, kind: Kind, shader: &Shader) -> Result<Job, String> {
        let mut pipelines = tools.manifest.pipeline.iter();
        let pipeline = pipelines
            .find(|p| p.name == kind.pipeline())
            .ok_or("tools.toml has no such pipeline")?;
        let command: &Command = &pipeline.command[0];
        // Only the names of the outputs, which the filter below removes.
        let none = Files {
            dir: PathBuf::new(),
            spv: PathBuf::from("<out>"),
            wgsl: PathBuf::from("<out>"),
            log: PathBuf::new(),
        };
        let line = command.line(shader, &pipeline.step[0].more, &none);
        let mut words: Vec<String> = Vec::new();
        for word in line {
            let word = word.to_string_lossy().into_owned();
            match word.as_str() {
                "<out>" => drop(words.pop()),
                // Only the program knows this one, not the library.
                "-nologo" => (),
                "-O3" if kind == Kind::DxcOd => words.push("-Od".to_string()),
                "-O3" if kind == Kind::DxcOdVd => {
                    words.extend(["-Od".to_string(), "-Vd".to_string()]);
                }
                _ => words.push(word),
            }
        }
        let bytes = words.iter().map(|w| CString::new(w.as_str()));
        Ok(Job {
            shader: shader.clone(),
            bytes: bytes.collect::<Result<_, _>>().map_err(|e| e.to_string())?,
            words: words.iter().map(HSTRING::from).collect(),
        })
    }
}

impl Compiler {
    pub fn new(tools: &Tools, kind: Kind) -> Result<Compiler, String> {
        let library = |tool: &str, name: &str| {
            let program = tools.program(tool).ok_or(format!("no {tool}"))?;
            Ok::<_, String>(program.with_file_name(name))
        };
        Ok(match kind {
            Kind::Wgslift => Compiler::Wgslift { naga: false },
            Kind::WgsliftNaga => Compiler::Wgslift { naga: true },
            Kind::Slang => Compiler::Slang(Slang::load(&library("slangc", "slang-compiler.dll")?)?),
            _ => Compiler::Dxc {
                dxc: Dxc::load(&library("dxc", "dxcompiler.dll")?)?,
                naga: kind == Kind::DxcNaga,
            },
        })
    }

    /// Compiles once and gives the size of the output.
    pub fn run(&self, job: &Job) -> Result<usize, String> {
        match self {
            Compiler::Wgslift { naga: false } => Ok(wgslift(&job.shader)?.len()),
            Compiler::Wgslift { naga: true } => {
                let wgsl = wgslift(&job.shader)?;
                let module = naga::front::wgsl::parse_str(&wgsl);
                validate(&module.map_err(|e| format!("naga: {e}"))?)?;
                Ok(wgsl.len())
            }
            Compiler::Slang(slang) => slang.compile(&job.bytes),
            Compiler::Dxc { dxc, naga: false } => dxc.compile(&job.shader, &job.words, <[u8]>::len),
            Compiler::Dxc { dxc, naga: true } => {
                dxc.compile(&job.shader, &job.words, spirv_to_wgsl)?
            }
        }
    }
}

/// The include rule of the command line of wgslift.
struct Includes<'a>(&'a [PathBuf]);

impl wgslift::syntax::IncludeResolver for Includes<'_> {
    fn resolve(
        &mut self,
        path: &str,
        angled: bool,
        includer: &str,
    ) -> Result<(String, String), String> {
        let near = Path::new(includer).parent().map(|dir| dir.join(path));
        let near = near.filter(|_| !angled).into_iter();
        near.chain(self.0.iter().map(|dir| dir.join(path)))
            .find_map(|file| Some((file.display().to_string(), read(&file).ok()?)))
            .ok_or_else(|| format!("cannot find `{path}`"))
    }
}

fn read(file: &Path) -> Result<String, String> {
    let bytes = std::fs::read(file).map_err(|e| format!("cannot read {}: {e}", file.display()))?;
    Ok(String::from_utf8(bytes)
        .unwrap_or_else(|e| e.into_bytes().into_iter().map(char::from).collect()))
}

fn wgslift(shader: &Shader) -> Result<String, String> {
    let text = read(&shader.path)?;
    let mut includes = Includes(&shader.include_dirs);
    // The same settings as the command line in tools.toml.
    let options = wgslift::Options {
        stage: match shader.stage.as_str() {
            "vertex" => wgslift::Stage::Vertex,
            "pixel" => wgslift::Stage::Fragment,
            _ => wgslift::Stage::Compute,
        },
        entry_point: shader.entry.clone(),
        dialect: match shader.language.as_str() {
            "hlsl-2021" => wgslift::Dialect::modern(),
            "d3d9" => wgslift::Dialect::d3d9_legacy(),
            _ => wgslift::Dialect::d3d11(),
        },
        defines: shader.defines.clone(),
        includes: Some(&mut includes),
        bindings: wgslift::Bindings::Registers(wgslift::RegisterShifts {
            b: 0,
            t: 100,
            s: 300,
            u: 500,
            counter: 700,
        }),
        ..Default::default()
    };
    let name = shader.path.display().to_string();
    wgslift::translate(&name, &text, options)
        .map(|output| output.wgsl)
        .map_err(|failed| match failed.diagnostics.first() {
            Some(first) => first.render(&failed.files).to_string(),
            None => "no diagnostic".to_string(),
        })
}

fn load(path: &Path) -> Result<windows::Win32::Foundation::HMODULE, String> {
    // SAFETY: the path is a valid string, and the library stays loaded.
    unsafe { LoadLibraryExW(&HSTRING::from(path), None, LOAD_WITH_ALTERED_SEARCH_PATH) }
        .map_err(|e| format!("cannot load {}: {e}", path.display()))
}

/// The flat C functions of `slang-compiler.dll`, and one global session.
pub struct Slang {
    session: *mut c_void,
    create: unsafe extern "C" fn(*mut c_void) -> *mut c_void,
    arguments: unsafe extern "C" fn(*mut c_void, *const *const c_char, c_int) -> c_int,
    compile: unsafe extern "C" fn(*mut c_void) -> c_int,
    source: unsafe extern "C" fn(*mut c_void, c_int) -> *const c_char,
    messages: unsafe extern "C" fn(*mut c_void) -> *const c_char,
    destroy: unsafe extern "C" fn(*mut c_void),
    end: unsafe extern "C" fn(*mut c_void),
}

impl Drop for Slang {
    fn drop(&mut self) {
        // SAFETY: no request of the session is alive.
        unsafe { (self.end)(self.session) }
    }
}

impl Slang {
    // The fields name the types.
    #[allow(clippy::missing_transmute_annotations)]
    fn load(path: &Path) -> Result<Slang, String> {
        let library = load(path)?;
        let find = |name: PCSTR| {
            // SAFETY: the library is loaded and the name ends with a zero.
            unsafe { GetProcAddress(library, name) }.ok_or("slang-compiler.dll has other functions")
        };
        // SAFETY: the types are the ones of the C interface of Slang.
        unsafe {
            let new: unsafe extern "C" fn(*const c_char) -> *mut c_void =
                std::mem::transmute(find(s!("spCreateSession"))?);
            Ok(Slang {
                session: new(std::ptr::null()),
                create: std::mem::transmute(find(s!("spCreateCompileRequest"))?),
                arguments: std::mem::transmute(find(s!("spProcessCommandLineArguments"))?),
                compile: std::mem::transmute(find(s!("spCompile"))?),
                source: std::mem::transmute(find(s!("spGetEntryPointSource"))?),
                messages: std::mem::transmute(find(s!("spGetDiagnosticOutput"))?),
                destroy: std::mem::transmute(find(s!("spDestroyCompileRequest"))?),
                end: std::mem::transmute(find(s!("spDestroySession"))?),
            })
        }
    }

    fn compile(&self, args: &[CString]) -> Result<usize, String> {
        let args: Vec<*const c_char> = args.iter().map(|a| a.as_ptr()).collect();
        // SAFETY: the session is alive, the arguments live past the calls, and the text
        // belongs to the request until it is destroyed.
        unsafe {
            let request = (self.create)(self.session);
            let good = (self.arguments)(request, args.as_ptr(), args.len() as c_int) >= 0
                && (self.compile)(request) >= 0;
            let text = match good {
                true => (self.source)(request, 0),
                false => (self.messages)(request),
            };
            let text = match text.is_null() {
                true => String::new(),
                false => CStr::from_ptr(text).to_string_lossy().into_owned(),
            };
            (self.destroy)(request);
            match good && !text.is_empty() {
                true => Ok(text.len()),
                false => Err(text),
            }
        }
    }
}

/// DXC through its COM interface.
pub struct Dxc {
    compiler: IDxcCompiler3,
    utils: IDxcUtils,
    includes: IDxcIncludeHandler,
}

impl Dxc {
    #[allow(clippy::missing_transmute_annotations)]
    fn load(path: &Path) -> Result<Dxc, String> {
        let library = load(path)?;
        // SAFETY: `DxcCreateInstance` has this type, and each IID is from its interface.
        unsafe {
            let create: DxcCreateInstanceProc =
                std::mem::transmute(GetProcAddress(library, s!("DxcCreateInstance")));
            let create = create.ok_or("dxcompiler.dll has no DxcCreateInstance")?;
            let mut compiler = std::ptr::null_mut();
            let mut utils = std::ptr::null_mut();
            create(&CLSID_DxcCompiler, &IDxcCompiler3::IID, &mut compiler)
                .and_then(|| create(&CLSID_DxcUtils, &IDxcUtils::IID, &mut utils).ok())
                .map_err(|e| format!("DXC is too old: {e}"))?;
            let utils = IDxcUtils::from_raw(utils);
            let includes = utils.CreateDefaultIncludeHandler();
            Ok(Dxc {
                compiler: IDxcCompiler3::from_raw(compiler),
                includes: includes.map_err(|e| e.to_string())?,
                utils,
            })
        }
    }

    /// Compiles to SPIR-V and gives it to `then`.
    fn compile<R>(
        &self,
        shader: &Shader,
        words: &[HSTRING],
        then: impl Fn(&[u8]) -> R,
    ) -> Result<R, String> {
        let words: Vec<PCWSTR> = words.iter().map(|w| PCWSTR(w.as_ptr())).collect();
        let fail = |e: windows::core::Error| e.to_string();
        // SAFETY: the source and the arguments live past the call, and the object is alive
        // while its bytes are read.
        unsafe {
            let source = self
                .utils
                .LoadFile(&HSTRING::from(shader.path.as_path()), None);
            let source = source.map_err(fail)?;
            let buffer = DxcBuffer {
                Ptr: source.GetBufferPointer(),
                Size: source.GetBufferSize(),
                Encoding: 0,
            };
            let result: IDxcResult = self
                .compiler
                .Compile(&buffer, Some(&words), &self.includes)
                .map_err(fail)?;
            if result.GetStatus().map_err(fail)?.is_err() {
                let errors = result.GetErrorBuffer().map_err(fail)?;
                let pointer = errors.GetBufferPointer().cast::<u8>();
                let text = std::slice::from_raw_parts(pointer, errors.GetBufferSize());
                return Err(String::from_utf8_lossy(text).into_owned());
            }
            let mut object: Option<IDxcBlob> = None;
            let output = result.GetOutput(DXC_OUT_OBJECT, &mut None, &mut object);
            output.map_err(fail)?;
            let object = object.ok_or("DXC gave no code")?;
            let pointer = object.GetBufferPointer().cast::<u8>();
            Ok(then(std::slice::from_raw_parts(
                pointer,
                object.GetBufferSize(),
            )))
        }
    }
}

pub fn validate(module: &naga::Module) -> Result<naga::valid::ModuleInfo, String> {
    use naga::valid::{Capabilities, ValidationFlags, Validator};
    Validator::new(ValidationFlags::all(), Capabilities::all())
        .validate(module)
        .map_err(|e| format!("naga: {e}"))
}

/// What the naga program does: read, validate, write.
fn spirv_to_wgsl(spirv: &[u8]) -> Result<usize, String> {
    let options = naga::front::spv::Options {
        adjust_coordinate_space: false,
        // As its command line does.
        strict_capabilities: false,
        ..Default::default()
    };
    let module =
        naga::front::spv::parse_u8_slice(spirv, &options).map_err(|e| format!("naga: {e}"))?;
    let info = validate(&module)?;
    let flags = naga::back::wgsl::WriterFlags::empty();
    naga::back::wgsl::write_string(&module, &info, flags)
        .map(|text| text.len())
        .map_err(|e| format!("naga: {e}"))
}
