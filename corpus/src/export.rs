//! Writes the shaders that a reference compiler accepts as inputs for other programs.

use std::io::Write;
use std::path::{Path, PathBuf};

use serde::Serialize;

use crate::adapter;
use crate::reference::{self, Verdict};
use crate::shaders::{Shader, discover};
use crate::sources::{Source, Stage};

/// One line of `shaders.jsonl`: everything that a compiler needs for one shader.
#[derive(Serialize)]
struct Line<'a> {
    /// Of the held-out set: a program that reads this prints totals only.
    holdout: bool,
    id: String,
    project: &'a str,
    domain: &'a str,
    file: &'a str,
    entry: &'a str,
    stage: Stage,
    model: &'a str,
    defines: &'a [(String, String)],
    dxc_args: &'a [String],
    accepted_by: Option<String>,
    /// The size after the preprocessor, with the include files.
    expanded_bytes: usize,
    /// The file to compile. Its name always ends in `.hlsl`.
    path: PathBuf,
    include_dirs: Vec<PathBuf>,
}

pub fn run(
    mut sources: Vec<Source>,
    cache: &Path,
    out: &Path,
    holdout: bool,
    reference: bool,
    jobs: usize,
) -> Result<(), String> {
    if !holdout {
        sources.retain(|s| !s.holdout);
    }
    // Discovery sees all sources, so a held-out copy of a development shader is dropped.
    let mut shaders = discover(&sources, cache, jobs).shaders;
    shaders.retain(|s| s.source.holdout == holdout && s.stage().in_webgpu());
    let verdicts = reference::check(&shaders, cache, reference, jobs)?;

    let fail = |e: std::io::Error| format!("cannot write to {}: {e}", out.display());
    let texts = out.join("src");
    std::fs::create_dir_all(&texts).map_err(fail)?;
    let mut file = std::fs::File::create(out.join("shaders.jsonl")).map_err(fail)?;
    let (mut written, mut unknown) = (0, 0);
    for (shader, verdict) in shaders.iter().zip(verdicts) {
        let Some(verdict) = verdict.filter(|v| v.verdict != Verdict::Unknown) else {
            unknown += 1;
            continue;
        };
        if verdict.verdict == Verdict::Valid {
            let line = line(shader, verdict.accepted_by, &texts).map_err(fail)?;
            let line = serde_json::to_string(&line).expect("a plain struct");
            writeln!(file, "{line}").map_err(fail)?;
            written += 1;
        }
    }
    println!(
        "{written} valid shaders of {}, {unknown} without a verdict of a reference compiler",
        shaders.len()
    );
    Ok(())
}

fn line<'a>(
    shader: &'a Shader,
    accepted_by: Option<String>,
    texts: &Path,
) -> std::io::Result<Line<'a>> {
    let input = &shader.input;
    let id = reference::key(shader);
    let mut path = input.path.clone();
    let hlsl = path
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("hlsl"));
    if input.generated || !hlsl {
        let copy = texts.join(format!("{id}.hlsl"));
        match input.generated {
            true => std::fs::write(&copy, reference::standalone(input))?,
            false => drop(std::fs::copy(&path, &copy)?),
        }
        path = copy;
    }
    let toks = adapter::expand(
        &input.path,
        &input.text,
        &input.defines,
        &input.include_dirs,
    );
    // The folder of the file is the last one, as in the reference compile.
    let dirs = input.include_dirs.iter().map(PathBuf::as_path);
    let dirs = dirs.chain(input.path.parent());
    Ok(Line {
        holdout: shader.source.holdout,
        id,
        project: &shader.source.name,
        domain: &shader.source.domain,
        file: &shader.file,
        entry: &input.entry,
        stage: shader.stage(),
        model: &shader.model,
        defines: &input.defines,
        dxc_args: &shader.dxc_args,
        accepted_by,
        expanded_bytes: toks.iter().map(|t| t.text.len() + 1).sum(),
        path: std::path::absolute(path)?,
        include_dirs: dirs.map(std::path::absolute).collect::<Result<_, _>>()?,
    })
}
