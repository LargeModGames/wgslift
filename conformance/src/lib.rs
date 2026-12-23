//! Differential execution tests for wgslift: the same HLSL runs through a Direct3D
//! compiler and through wgslift and wgpu, and the outputs are compared.

pub mod case;
pub mod check;
pub mod compare;
pub mod data;
pub mod directive;
pub mod engine;
pub mod fuzz;
pub mod generate;
pub mod gpu;
pub mod image;
pub mod layout;
pub mod pool;
pub mod print;
pub mod reduce;
#[cfg(windows)]
pub mod reference;
pub mod report;
pub mod translate;
pub mod tree;

/// The folder of `dxcompiler.dll` and `dxil.dll`: `WGSLIFT_DXC_DIR`, or the newest
/// Windows SDK.
pub fn dxc_folder() -> std::path::PathBuf {
    if let Some(folder) = std::env::var_os("WGSLIFT_DXC_DIR") {
        return folder.into();
    }
    let program_files = std::env::var_os("ProgramFiles(x86)").unwrap_or_default();
    let root = std::path::Path::new(&program_files).join("Windows Kits/10/bin");
    let mut versions: Vec<_> = std::fs::read_dir(&root)
        .into_iter()
        .flatten()
        .flatten()
        .map(|entry| entry.path().join("x64"))
        .filter(|folder| folder.join("dxcompiler.dll").exists())
        .collect();
    versions.sort();
    versions.pop().unwrap_or(root)
}
