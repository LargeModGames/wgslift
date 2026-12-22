//! Translates every pixel shader in `shaders/` while the crate is built.

use std::fmt::Write;
use std::path::{Path, PathBuf};
use std::{env, fs};

use wgslift::Options;
use wgslift::syntax::IncludeResolver;

struct Folder(PathBuf);

impl IncludeResolver for Folder {
    fn resolve(&mut self, path: &str, _: bool, _: &str) -> Result<(String, String), String> {
        let file = self.0.join(path);
        let text = fs::read_to_string(&file).map_err(|e| format!("cannot read `{path}`: {e}"))?;
        Ok((file.display().to_string(), text))
    }
}

fn main() {
    println!("cargo::rerun-if-changed=shaders");
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    let mut folder = Folder("shaders".into());
    for entry in fs::read_dir("shaders").unwrap() {
        let path = entry.unwrap().path();
        if path.extension().is_some_and(|e| e == "hlsl") {
            translate(&path, &mut folder, &out);
        }
    }
}

fn translate(path: &Path, includes: &mut Folder, out: &Path) {
    let options = Options {
        includes: Some(includes),
        ..Default::default()
    };
    let source = fs::read_to_string(path).unwrap();
    match wgslift::translate(&path.display().to_string(), &source, options) {
        Ok(output) => {
            for warning in &output.diagnostics {
                println!("cargo::warning={}", warning.display(&output.files));
            }
            // The bindings become constants, such as `IMAGE`.
            let mut constants = String::new();
            for binding in &output.reflection.bindings {
                let (name, number) = (binding.name.to_uppercase(), binding.binding);
                writeln!(constants, "pub const {name}: u32 = {number};").unwrap();
            }
            let name = Path::new(path.file_stem().unwrap());
            fs::write(out.join(name.with_extension("wgsl")), output.wgsl).unwrap();
            fs::write(out.join(name.with_extension("rs")), constants).unwrap();
        }
        Err(failed) => {
            for problem in &failed.diagnostics {
                println!("cargo::error={}", problem.display(&failed.files));
            }
        }
    }
}
