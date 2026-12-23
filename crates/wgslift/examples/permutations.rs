//! Translates every entry point of a file with `#include`s, for each set of macros, and
//! lists the files that a hot reload has to watch.

use std::path::{Path, PathBuf};

use wgslift::syntax::{IncludeResolver, SourceFiles};
use wgslift::{Failed, Options, Output};

/// Finds `"file"` next to the file that includes it, and `<file>` in a folder of the engine.
struct Includes {
    engine: PathBuf,
}

impl IncludeResolver for Includes {
    fn resolve(
        &mut self,
        path: &str,
        angled: bool,
        includer: &str,
    ) -> Result<(String, String), String> {
        let file = match angled {
            true => self.engine.join(path),
            false => Path::new(includer).with_file_name(path),
        };
        let text = std::fs::read_to_string(&file).map_err(|e| format!("{path}: {e}"))?;
        // The name comes back as `includer`, and in the messages.
        Ok((file.to_string_lossy().into_owned(), text))
    }
}

/// Every entry point of `file` with the macros of one variant.
fn variant(
    file: &Path,
    includes: &mut Includes,
    defines: &[(&str, &str)],
) -> Result<Vec<Output>, Failed> {
    let name = file.to_string_lossy();
    let text = std::fs::read_to_string(file).expect("the shader exists");
    let defines: Vec<_> = defines
        .iter()
        .map(|(name, value)| (name.to_string(), value.to_string()))
        .collect();
    let mut options = Options {
        defines: defines.clone(),
        includes: Some(&mut *includes),
        ..Default::default()
    };
    let entries = wgslift::entry_points(&name, &text, &mut options)?;
    assert!(!entries.is_empty(), "{name} has no entry point");
    let mut outputs = Vec::new();
    for entry in entries {
        let options = Options {
            stage: entry.stage,
            entry_point: entry.name,
            defines: defines.clone(),
            includes: Some(&mut *includes),
            ..Default::default()
        };
        outputs.push(wgslift::translate(&name, &text, options)?);
    }
    Ok(outputs)
}

/// The names of the files that were read. `SourceFiles` also has the text of each macro of
/// the host, with a name in angle brackets.
fn watched(files: &SourceFiles) -> impl Iterator<Item = &str> {
    let names = files.iter().map(|file| file.name.as_str());
    names.filter(|name| !name.starts_with('<'))
}

fn main() {
    let shaders = Path::new(env!("CARGO_MANIFEST_DIR")).join("examples/shaders");
    let mut includes = Includes {
        engine: shaders.join("engine"),
    };
    let file = shaders.join("fog.hlsl");
    for defines in [&[][..], &[("FOG", "1")]] {
        match variant(&file, &mut includes, defines) {
            Ok(outputs) => {
                for output in outputs {
                    let bytes = output.wgsl.len();
                    println!(
                        "{} {defines:?}: {bytes} bytes",
                        output.reflection.entry_point
                    );
                    for file in watched(&output.files) {
                        println!("    watch {file}");
                    }
                }
            }
            Err(failed) => eprint!("{failed}"),
        }
    }
}

#[test]
fn the_macros_change_the_bindings() {
    let shaders = Path::new(env!("CARGO_MANIFEST_DIR")).join("examples/shaders");
    let mut includes = Includes {
        engine: shaders.join("engine"),
    };
    let file = shaders.join("fog.hlsl");
    let mut entries = |defines: &[(&str, &str)]| -> Vec<(String, usize)> {
        let outputs = variant(&file, &mut includes, defines).unwrap();
        for output in &outputs {
            assert_eq!(watched(&output.files).count(), 3);
        }
        let reflections = outputs.into_iter().map(|o| o.reflection);
        reflections
            .map(|r| (r.entry_point, r.bindings.len()))
            .collect()
    };
    assert_eq!(entries(&[]), [("vs".into(), 1), ("ps".into(), 2)]);
    assert_eq!(
        entries(&[("FOG", "1")]),
        [("vs".into(), 1), ("ps".into(), 3)]
    );
    main();
}
