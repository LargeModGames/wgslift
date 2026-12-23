//! The only module that uses the wgslift API. Update it when the API changes.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use naga::valid::{Capabilities, ShaderStages, SubgroupOperationSet, ValidationFlags, Validator};
use serde::Serialize;
use wgslift::syntax::{
    self, Diagnostic, FileId, IncludeResolver, Severity, SourceFiles, TokenKind,
};
use wgslift::{Dialect, Options};

use crate::sources::Stage;

/// One token, after preprocessing or as written.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Tok {
    pub text: String,
    pub word: bool,
    /// The token is in the main file, not in an included one.
    pub in_main: bool,
}

/// What wgslift needs to know about one entry point.
#[derive(Debug, Clone)]
pub struct Input {
    pub path: PathBuf,
    pub text: Arc<str>,
    /// `text` is not the file as it is on disk.
    pub generated: bool,
    pub entry: String,
    pub stage: Stage,
    /// The major version of the shader model.
    pub model: u8,
    pub defines: Vec<(String, String)>,
    pub include_dirs: Vec<PathBuf>,
    /// The MilkDrop environment.
    pub prelude: Option<&'static str>,
    pub predeclare: &'static [(String, String)],
}

/// How far one translation came.
#[derive(Debug, Default)]
pub struct Attempt {
    pub parsed: bool,
    /// Today `translate` reports type errors and printing as one step, so this is
    /// the same as `output.is_some()`.
    pub checked: bool,
    pub output: Option<wgslift::Output>,
    /// In the order of the source.
    pub errors: Vec<Error>,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct Error {
    pub message: String,
    /// The file name and the line. Empty when the error has no place.
    pub at: String,
}

impl Error {
    pub fn new(message: String) -> Error {
        Error {
            message,
            at: String::new(),
        }
    }
}

pub fn lex(text: &str) -> Vec<Tok> {
    syntax::lexer::lex(FileId(0), text, &mut Vec::new())
        .into_iter()
        .map(|t| tok(t, FileId(0)))
        .collect()
}

/// The preprocessed token stream, also when the preprocessor reports errors.
pub fn expand(
    path: &Path,
    text: &str,
    defines: &[(String, String)],
    include_dirs: &[PathBuf],
) -> Vec<Tok> {
    let mut files = SourceFiles::default();
    let main = files.add(path.display().to_string(), text);
    let mut includes = Includes::new(path, include_dirs);
    syntax::pp::preprocess(&mut files, main, defines, &mut includes, &mut Vec::new())
        .into_iter()
        .map(|t| tok(t, main))
        .collect()
}

fn tok(token: syntax::Token, main: FileId) -> Tok {
    Tok {
        word: token.kind == TokenKind::Ident,
        in_main: token.site().file == main,
        text: token.text,
    }
}

pub fn translate(input: &Input) -> Attempt {
    let name = input.path.display().to_string();
    let mut includes = Includes::new(&input.path, &input.include_dirs);
    let parsed = syntax::parse(
        &name,
        &input.text,
        syntax::Options {
            defines: input.defines.clone(),
            prelude: input.prelude.map(str::to_string),
            includes: Some(&mut includes),
            fxc: input.model < 6,
        },
    );
    if parsed.has_errors() {
        return Attempt {
            errors: errors(&parsed.diagnostics, &parsed.files),
            ..Default::default()
        };
    }
    let stage = match input.stage {
        Stage::Vertex => wgslift::Stage::Vertex,
        Stage::Pixel => wgslift::Stage::Fragment,
        Stage::Compute => wgslift::Stage::Compute,
        other => {
            return Attempt {
                parsed: true,
                errors: vec![Error::new(format!(
                    "{} shaders are not supported",
                    other.name()
                ))],
                ..Default::default()
            };
        }
    };
    let options = Options {
        stage,
        entry_point: input.entry.clone(),
        dialect: match input.model {
            0..4 => Dialect::d3d9_legacy(),
            4 | 5 => Dialect::d3d11(),
            _ => Dialect::modern(),
        },
        defines: input.defines.clone(),
        prelude: input.prelude.map(str::to_string),
        predeclare: input.predeclare.to_vec(),
        includes: Some(&mut includes),
        target: wgslift::Target::Naga,
        ..Default::default()
    };
    match wgslift::translate(&name, &input.text, options) {
        Ok(output) => Attempt {
            parsed: true,
            checked: true,
            output: Some(output),
            errors: Vec::new(),
        },
        Err(failed) => Attempt {
            parsed: true,
            errors: errors(&failed.diagnostics, &failed.files),
            ..Default::default()
        },
    }
}

fn errors(diagnostics: &[Diagnostic], files: &SourceFiles) -> Vec<Error> {
    let mut errors: Vec<Error> = diagnostics
        .iter()
        .filter(|d| d.severity == Severity::Error)
        .map(|d| {
            let place = files.location(d.span).to_string().replace('\\', "/");
            Error {
                message: d.message.clone(),
                at: place.rsplit('/').next().unwrap_or_default().to_string(),
            }
        })
        .collect();
    if errors.is_empty() {
        errors.push(Error::new("failed without a diagnostic".to_string()));
    }
    errors
}

/// Parses and validates the module the way wgpu would on a device with the optional
/// features that wgslift uses, and compares the reflection with it.
pub fn validate(output: &wgslift::Output) -> Result<(), String> {
    let wgsl = &output.wgsl;
    let first_line = |report: String| {
        let line = report.lines().find(|l| !l.trim().is_empty());
        line.unwrap_or("empty report").trim().to_string()
    };
    let module =
        naga::front::wgsl::parse_str(wgsl).map_err(|e| first_line(e.emit_to_string(wgsl)))?;
    let features = Capabilities::SUBGROUP
        | Capabilities::PRIMITIVE_INDEX
        | Capabilities::CLIP_DISTANCES
        | Capabilities::SHADER_FLOAT16_IN_FLOAT32
        | Capabilities::STORAGE_TEXTURE_16BIT_NORM_FORMATS;
    let info = Validator::new(ValidationFlags::all(), Capabilities::default() | features)
        .subgroup_stages(ShaderStages::COMPUTE | ShaderStages::FRAGMENT)
        .subgroup_operations(SubgroupOperationSet::all())
        .validate(&module)
        .map_err(|e| first_line(e.emit_to_string(wgsl)))?;
    crate::reflection::check(&output.reflection, &module, &info)
        .map_err(|e| format!("the reflection is wrong: {e}"))
}

/// Finds an include next to the file that names it, next to the main file, then in
/// the include folders.
struct Includes<'a> {
    main_dir: &'a Path,
    dirs: &'a [PathBuf],
}

impl<'a> Includes<'a> {
    fn new(main: &'a Path, dirs: &'a [PathBuf]) -> Includes<'a> {
        Includes {
            main_dir: main.parent().unwrap_or(Path::new("")),
            dirs,
        }
    }
}

impl IncludeResolver for Includes<'_> {
    fn resolve(
        &mut self,
        path: &str,
        _angled: bool,
        includer: &str,
    ) -> Result<(String, String), String> {
        let path = path.replace('\\', "/");
        let near = Path::new(includer).parent().unwrap_or(Path::new(""));
        [near, self.main_dir]
            .into_iter()
            .chain(self.dirs.iter().map(PathBuf::as_path))
            .find_map(|dir| {
                let file = normalize(&dir.join(&path));
                read_text(&file).map(|text| (file.display().to_string(), text))
            })
            .ok_or_else(|| format!("cannot find `{path}`"))
    }
}

/// Resolves `..`, so that a file with `#pragma once` has one name.
fn normalize(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for part in path.components() {
        match part {
            std::path::Component::ParentDir => {
                out.pop();
            }
            std::path::Component::CurDir => {}
            _ => out.push(part),
        }
    }
    out
}

/// The text of a source file. Old samples have files in UTF-16 and in Windows-1252.
pub fn read_text(path: &Path) -> Option<String> {
    let bytes = std::fs::read(path).ok()?;
    let utf16 = |decode: fn([u8; 2]) -> u16| {
        let units: Vec<u16> = bytes[2..]
            .as_chunks()
            .0
            .iter()
            .map(|c| decode(*c))
            .collect();
        String::from_utf16_lossy(&units)
    };
    Some(match bytes.as_slice() {
        [0xff, 0xfe, ..] => utf16(u16::from_le_bytes),
        [0xfe, 0xff, ..] => utf16(u16::from_be_bytes),
        _ => String::from_utf8_lossy(&bytes).into_owned(),
    })
}
