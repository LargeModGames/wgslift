//! FXC and DXC as libraries.

use std::ffi::CString;

use windows::Win32::Graphics::Direct3D::Dxc::{
    CLSID_DxcCompiler, CLSID_DxcUtils, DXC_CP_UTF8, DXC_OUT_ERRORS, DXC_OUT_OBJECT, DxcBuffer,
    DxcCreateInstanceProc, IDxcBlob, IDxcBlobUtf8, IDxcCompiler3, IDxcResult, IDxcUtils,
};
use windows::Win32::Graphics::Direct3D::Fxc::{
    D3DCOMPILE_ENABLE_BACKWARDS_COMPATIBILITY, D3DCOMPILE_ENABLE_STRICTNESS,
    D3DCOMPILE_IEEE_STRICTNESS, D3DCOMPILE_OPTIMIZATION_LEVEL3, D3DCOMPILE_SKIP_OPTIMIZATION,
    D3DCompile, D3DReflect,
};
use windows::Win32::Graphics::Direct3D::{D3D_SHADER_MACRO, ID3DBlob, ID3DInclude};
use windows::Win32::Graphics::Direct3D12::ID3D12ShaderReflection;
use windows::Win32::System::LibraryLoader::{
    GetProcAddress, LOAD_WITH_ALTERED_SEARCH_PATH, LoadLibraryExW,
};
use windows::core::{HSTRING, Interface, PCSTR, PCWSTR, s};

use crate::case::Case;
use crate::report::{Class, Failure};

fn blob_bytes(blob: &ID3DBlob) -> &[u8] {
    // SAFETY: the blob owns this memory, and the borrow keeps the blob alive.
    unsafe {
        std::slice::from_raw_parts(blob.GetBufferPointer().cast::<u8>(), blob.GetBufferSize())
    }
}

/// The flags of D3DCompile for the names in an `fxc` directive.
fn fxc_flags(names: &[String]) -> Result<u32, String> {
    names.iter().try_fold(0, |flags, name| {
        let flag = match name.as_str() {
            "ieee" => D3DCOMPILE_IEEE_STRICTNESS,
            "od" => D3DCOMPILE_SKIP_OPTIMIZATION,
            "o3" => D3DCOMPILE_OPTIMIZATION_LEVEL3,
            "strict" => D3DCOMPILE_ENABLE_STRICTNESS,
            "legacy" => D3DCOMPILE_ENABLE_BACKWARDS_COMPATIBILITY,
            _ => return Err(format!("unknown FXC switch `{name}`")),
        };
        Ok(flags | flag)
    })
}

/// Compiles the shader of a case with FXC.
pub fn fxc_case(case: &Case, profile: &str) -> Result<Vec<u8>, Failure> {
    let flags = fxc_flags(&case.fxc)?;
    fxc(&case.hlsl, &case.entry, profile, &case.defines, flags)
        .map_err(|e| Failure::new(Class::ReferenceRejects, e))
}

/// Compiles with FXC. The error is the text of the compiler.
pub fn fxc(
    source: &str,
    entry: &str,
    profile: &str,
    defines: &[(String, String)],
    flags: u32,
) -> Result<Vec<u8>, String> {
    let text = |s: &str| CString::new(s).map_err(|_| "a zero byte in the shader".to_string());
    let (entry, profile) = (text(entry)?, text(profile)?);
    let defines: Vec<_> = defines
        .iter()
        .map(|(name, value)| Ok((text(name)?, text(value)?)))
        .collect::<Result<_, String>>()?;
    let mut macros: Vec<_> = defines
        .iter()
        .map(|(name, value)| D3D_SHADER_MACRO {
            Name: PCSTR(name.as_ptr().cast()),
            Definition: PCSTR(value.as_ptr().cast()),
        })
        .collect();
    macros.push(D3D_SHADER_MACRO::default());
    let mut code = None;
    let mut messages = None;
    // SAFETY: every pointer is to a local that lives past the call.
    let result = unsafe {
        D3DCompile(
            source.as_ptr().cast(),
            source.len(),
            s!("case.hlsl"),
            Some(macros.as_ptr()),
            None::<&ID3DInclude>,
            PCSTR(entry.as_ptr().cast()),
            PCSTR(profile.as_ptr().cast()),
            flags,
            0,
            &mut code,
            Some(&mut messages),
        )
    };
    match (result, code) {
        (Ok(()), Some(code)) => Ok(blob_bytes(&code).to_vec()),
        (result, _) => Err(match messages {
            Some(messages) => String::from_utf8_lossy(blob_bytes(&messages))
                .trim_end_matches(['\0', '\n'])
                .to_string(),
            None => format!("{result:?}"),
        }),
    }
}

/// The reflection of FXC bytecode for shader model 4 and 5.
pub fn fxc_reflection(code: &[u8]) -> Result<ID3D12ShaderReflection, String> {
    let mut pointer = std::ptr::null_mut();
    // SAFETY: on success the function returns an owned interface of the given IID.
    unsafe {
        D3DReflect(
            code.as_ptr().cast(),
            code.len(),
            &ID3D12ShaderReflection::IID,
            &mut pointer,
        )
        .map_err(|e| format!("no reflection: {e}"))?;
        Ok(ID3D12ShaderReflection::from_raw(pointer))
    }
}

/// DXC, loaded from `dxc_folder`.
pub struct Dxc {
    compiler: IDxcCompiler3,
    utils: IDxcUtils,
}

impl Dxc {
    pub fn load() -> Result<Dxc, String> {
        let folder = crate::dxc_folder();
        let load = |name: &str| {
            let path = HSTRING::from(folder.join(name).as_path());
            // SAFETY: the path is a valid string, and the libraries stay loaded.
            unsafe { LoadLibraryExW(&path, None, LOAD_WITH_ALTERED_SEARCH_PATH) }
                .map_err(|e| format!("cannot load {name} from {}: {e}", folder.display()))
        };
        // The compiler finds the validator that is loaded already. It signs the code.
        load("dxil.dll")?;
        let library = load("dxcompiler.dll")?;
        // SAFETY: `DxcCreateInstance` has this type, and each IID is from its interface.
        unsafe {
            let address = GetProcAddress(library, s!("DxcCreateInstance"));
            let create: DxcCreateInstanceProc = std::mem::transmute(address);
            let create = create.ok_or("dxcompiler.dll has no DxcCreateInstance")?;
            let mut compiler = std::ptr::null_mut();
            let mut utils = std::ptr::null_mut();
            create(&CLSID_DxcCompiler, &IDxcCompiler3::IID, &mut compiler)
                .and_then(|| create(&CLSID_DxcUtils, &IDxcUtils::IID, &mut utils).ok())
                .map_err(|e| format!("DXC is too old: {e}"))?;
            Ok(Dxc {
                compiler: IDxcCompiler3::from_raw(compiler),
                utils: IDxcUtils::from_raw(utils),
            })
        }
    }

    pub fn compile(
        &self,
        source: &str,
        profile: &str,
        case: Option<&Case>,
    ) -> Result<Vec<u8>, String> {
        let mut arguments: Vec<HSTRING> = ["-T", profile].map(HSTRING::from).to_vec();
        if let Some(case) = case {
            arguments.extend(["-E", &case.entry, "-HV", &case.hlsl_version].map(HSTRING::from));
            for (name, value) in &case.defines {
                arguments.extend([HSTRING::from("-D"), format!("{name}={value}").into()]);
            }
            arguments.extend(case.dxc.iter().map(HSTRING::from));
        }
        let arguments: Vec<_> = arguments.iter().map(|a| PCWSTR(a.as_ptr())).collect();
        let buffer = DxcBuffer {
            Ptr: source.as_ptr().cast(),
            Size: source.len(),
            Encoding: DXC_CP_UTF8.0,
        };
        // SAFETY: the buffer and the arguments live past the call, and each blob is
        // alive while its bytes are read.
        unsafe {
            let result: IDxcResult = self
                .compiler
                .Compile(&buffer, Some(&arguments), None)
                .map_err(|e| e.to_string())?;
            if result.GetStatus().map_err(|e| e.to_string())?.is_err() {
                let mut errors: Option<IDxcBlobUtf8> = None;
                let _ = result.GetOutput(DXC_OUT_ERRORS, &mut None, &mut errors);
                let text = errors.map(|e| e.GetStringPointer().to_string().unwrap_or_default());
                return Err(text.unwrap_or_default().trim_end().to_string());
            }
            let mut object: Option<IDxcBlob> = None;
            result
                .GetOutput(DXC_OUT_OBJECT, &mut None, &mut object)
                .map_err(|e| e.to_string())?;
            let object = object.ok_or("DXC gave no code")?;
            let pointer = object.GetBufferPointer().cast::<u8>();
            Ok(std::slice::from_raw_parts(pointer, object.GetBufferSize()).to_vec())
        }
    }

    pub fn reflection(&self, code: &[u8]) -> Result<ID3D12ShaderReflection, String> {
        let buffer = DxcBuffer {
            Ptr: code.as_ptr().cast(),
            Size: code.len(),
            Encoding: 0,
        };
        let mut pointer = std::ptr::null_mut();
        // SAFETY: on success the function returns an owned interface of the given IID.
        unsafe {
            self.utils
                .CreateReflection(&buffer, &ID3D12ShaderReflection::IID, &mut pointer)
                .map_err(|e| format!("no reflection: {e}"))?;
            Ok(ID3D12ShaderReflection::from_raw(pointer))
        }
    }
}
