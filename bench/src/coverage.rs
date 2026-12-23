//! Which shaders each pipeline translates, and which results the validators accept.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::inproc::validate as validate_module;
use crate::log::{self, Lines, Run};
use crate::shaders::{self, Listed, Shader};
use crate::tools::{End, Files, Pipeline, Tools};
use crate::totals::{self, Holdout, Total};

/// The time for one process.
pub const LIMIT: Duration = Duration::from_secs(30);

pub struct Options {
    /// The file `shaders.jsonl` of `corpus export`.
    pub shaders: PathBuf,
    pub results: PathBuf,
    pub work: PathBuf,
    pub jobs: usize,
    /// The pipelines to run, all when it is empty.
    pub only: Vec<String>,
    /// Only this many shaders, chosen by their hash.
    pub limit: Option<usize>,
    pub note: String,
}

/// What the two validators say.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Verdict {
    pub naga: bool,
    pub tint: bool,
}

/// What WebGPU needs for the storage textures of a shader.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Storage {
    Core,
    /// `texture-formats-tier1`, `texture-formats-tier2` or `bgra8unorm-storage`.
    Feature,
    Never,
}

/// One step of a pipeline for one shader.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Attempt {
    pub end: End,
    /// The program that did not succeed.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub at: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub raw: Option<Verdict>,
    /// The WGSL with other directives (see `edit`), when a validator rejects it as it is.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub edited: Option<Verdict>,
    /// Tint accepts the WGSL without the directives in it that turn off a check.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub checked: Option<bool>,
    /// Of WGSL that both validators accept and that has a storage texture.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub storage: Option<Storage>,
    #[serde(default)]
    pub wgsl_bytes: usize,
    /// How many entry points the WGSL has, for a program that renames them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub entries: Option<usize>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub message: String,
}

/// One pipeline for one shader: its steps in order, up to the first that both accept.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Row {
    pub id: String,
    pub tool: String,
    pub steps: Vec<Attempt>,
}

pub fn run(tools: &Tools, options: &Options) -> Result<(), String> {
    let pipelines = chosen(tools.pipelines().collect(), &options.only)?;
    let mut shaders = shaders::read(&options.shaders, &tools.manifest.project)?;
    let holdout = shaders.iter().any(|s| s.holdout);
    if holdout && options.limit.is_some() {
        return Err("the held-out set runs once, with every shader".to_string());
    }
    shaders.sort_by(|a, b| a.id.cmp(&b.id));
    shaders.truncate(options.limit.unwrap_or(usize::MAX));
    let earlier = match holdout {
        true => held_out(&options.results)?,
        false => Vec::new(),
    };
    for (_, part) in &earlier {
        no_second_run(&pipelines, part)?;
    }
    let development = match holdout {
        true => {
            let file = options.results.join("shaders.jsonl");
            let read = shaders::listed(&file, &tools.manifest.family);
            read.map_err(|e| format!("run the development part into these results first: {e}"))?
        }
        false => Vec::new(),
    };
    // Nothing about a held-out shader leaves the work folder.
    let folder = match holdout {
        true => options.work.join("holdout"),
        false => options.results.clone(),
    };
    let run = Run::open(&folder, tools, &options.note)?;
    let listed = classify(tools, &mut shaders, &folder, options)?;
    let unshared = shaders::unshared(&listed, &development);
    if let Some((_, first)) = earlier.first() {
        same_shaders(&first.all, &listed)?;
        same_shaders(&first.unshared, &unshared)?;
    }

    let file = folder.join("coverage.jsonl");
    let done: HashSet<(String, String)> = match file.is_file() {
        true => shaders::lines::<Row>(&file)?
            .into_iter()
            .map(|r| (r.id, r.tool))
            .collect(),
        false => HashSet::new(),
    };
    let all = shaders
        .iter()
        .flat_map(|s| pipelines.iter().map(move |p| (s, *p)));
    let open: Vec<(&Shader, &Pipeline)> = all
        .filter(|(s, p)| !done.contains(&(s.id.clone(), p.name.clone())))
        .collect();
    let log = Lines::open(file.clone())?;
    each(&open, options, |(shader, pipeline), files| {
        let steps = attempts(tools, shader, pipeline, files, holdout)?;
        log.add(&Row {
            id: shader.id.clone(),
            tool: pipeline.name.clone(),
            steps,
        })
    })?;
    if holdout {
        let mut rows: Vec<Row> = shaders::lines(&file)?;
        rows.retain(|r| pipelines.iter().any(|p| p.name == r.tool));
        let totals = Holdout {
            all: totals::totals(tools, &listed, &rows),
            unshared: totals::totals(tools, &unshared, &rows),
        };
        let (run_file, totals_file) = held_out_files(&options.results, earlier.len());
        log::write(&run_file, &run)?;
        log::write(&totals_file, &totals)?;
        drop(log);
        std::fs::remove_dir_all(&folder).map_err(|e| e.to_string())?;
        println!("every held-out shader");
        print(&totals.all);
        println!("\nwithout names of the development part");
        print(&totals.unshared);
    }
    Ok(())
}

/// Calls `run` for every item on `jobs` threads, each with its own files.
fn each<T: Sync>(
    items: &[T],
    options: &Options,
    run: impl Fn(&T, &Files) -> Result<(), String> + Sync,
) -> Result<(), String> {
    let next = AtomicUsize::new(0);
    let work = |worker: usize| {
        let files = Files::new(options.work.join(format!("w{worker}")))?;
        loop {
            let i = next.fetch_add(1, Ordering::Relaxed);
            let Some(item) = items.get(i) else {
                return Ok(());
            };
            run(item, &files)?;
            if i % 500 == 499 {
                eprintln!("{} of {}", i + 1, items.len());
            }
        }
    };
    let work = &work;
    std::thread::scope(|scope| {
        let threads: Vec<_> = (0..options.jobs.max(1))
            .map(|n| scope.spawn(move || work(n)))
            .collect();
        let ends = threads.into_iter().map(|t| t.join().expect("no panic"));
        ends.collect::<Result<Vec<()>, String>>().map(|_| ())
    })
}

/// Each pipeline has one held-out run. A pipeline that came later has its own files.
fn held_out_files(results: &Path, earlier: usize) -> (PathBuf, PathBuf) {
    let end = match earlier {
        0 => String::new(),
        n => format!("-{}", n + 1),
    };
    let file = |name: &str| results.join(format!("holdout-{name}{end}.json"));
    (file("run"), file("totals"))
}

/// The held-out runs in a folder of results.
pub fn held_out(results: &Path) -> Result<Vec<(Run, Holdout)>, String> {
    let mut out = Vec::new();
    loop {
        let (run, totals) = held_out_files(results, out.len());
        if !totals.is_file() {
            return Ok(out);
        }
        out.push((log::read(&run)?, log::read(&totals)?));
    }
}

/// The pipelines of `--only`, or all.
fn chosen<'a>(ready: Vec<&'a Pipeline>, only: &[String]) -> Result<Vec<&'a Pipeline>, String> {
    if let Some(name) = only.iter().find(|n| !ready.iter().any(|p| p.name == **n)) {
        return Err(format!("no pipeline {name}, or no program for it"));
    }
    let own = |p: &&Pipeline| only.is_empty() || only.contains(&p.name);
    Ok(ready.into_iter().filter(own).collect())
}

fn no_second_run(pipelines: &[&Pipeline], earlier: &Holdout) -> Result<(), String> {
    let done = |p: &&&Pipeline| earlier.all.iter().any(|t| t.tool == p.name);
    match pipelines.iter().find(done) {
        Some(p) => Err(format!("{} has its held-out result already", p.name)),
        None => Ok(()),
    }
}

fn same_shaders(first: &[Total], now: &[Listed]) -> Result<(), String> {
    let count = |t: &'_ Total| t.rates["strict both"].shaders;
    let first = first.iter().map(|t| (t.group.as_str(), count(t)));
    match first.collect::<BTreeMap<_, _>>() == totals::counts(now) {
        true => Ok(()),
        false => Err("the first held-out run had other shaders".to_string()),
    }
}

/// Finds the language of every shader with DXC. This keeps what is in `shaders.jsonl`.
fn classify(
    tools: &Tools,
    shaders: &mut [Shader],
    folder: &Path,
    options: &Options,
) -> Result<Vec<Listed>, String> {
    let file = folder.join("shaders.jsonl");
    let mut known: HashMap<String, String> = match file.is_file() {
        true => shaders::lines::<Listed>(&file)?
            .into_iter()
            .map(|s| (s.id, s.language))
            .collect(),
        false => HashMap::new(),
    };
    let open: Vec<&Shader> = shaders
        .iter()
        .filter(|s| !known.contains_key(&s.id))
        .collect();
    let log = Lines::open(file.clone())?;
    let compiler = &tools.manifest.classifier;
    each(&open, options, |shader, files| {
        let accepts = |version: &str| {
            let done = tools.run(compiler, shader, version, files, LIMIT)?;
            Ok::<_, String>(done.end == End::Success)
        };
        let hlsl_2018 = !shader.is_d3d9() && accepts("-HV 2018")?;
        let language = if shader.is_d3d9() {
            "d3d9"
        } else if accepts("-HV 2021")? {
            "hlsl-2021"
        } else if hlsl_2018 {
            "hlsl-2018"
        } else {
            "sm4-5"
        };
        log.add(&Listed {
            language: language.to_string(),
            hlsl_2018,
            ..shader.listed()
        })
    })?;
    let listed = shaders::listed(&file, &tools.manifest.family)?;
    known.extend(listed.iter().map(|s| (s.id.clone(), s.language.clone())));
    for shader in shaders {
        shader.language = known[&shader.id].clone();
    }
    Ok(listed)
}

fn attempts(
    tools: &Tools,
    shader: &Shader,
    pipeline: &Pipeline,
    files: &Files,
    holdout: bool,
) -> Result<Vec<Attempt>, String> {
    let mut steps = Vec::new();
    for step in &pipeline.step {
        let mut attempt = attempt(tools, shader, pipeline, &step.more, files)?;
        if holdout {
            attempt.message.clear();
        }
        let good = attempt.raw.is_some_and(|v| v.naga && v.tint);
        steps.push(attempt);
        if good {
            break;
        }
    }
    Ok(steps)
}

pub fn attempt(
    tools: &Tools,
    shader: &Shader,
    pipeline: &Pipeline,
    more: &str,
    files: &Files,
) -> Result<Attempt, String> {
    files.clear();
    let mut out = Attempt {
        end: End::Success,
        at: String::new(),
        raw: None,
        edited: None,
        checked: None,
        storage: None,
        wgsl_bytes: 0,
        entries: None,
        message: String::new(),
    };
    for command in &pipeline.command {
        let done = tools.run(command, shader, more, files, LIMIT)?;
        if done.end != End::Success {
            out.end = done.end;
            out.at = command.tool.clone();
            out.message = message(shader, files);
            return Ok(out);
        }
    }
    let wgsl = std::fs::read_to_string(&files.wgsl).unwrap_or_default();
    let attribute = match shader.stage.as_str() {
        "vertex" => "@vertex",
        "pixel" => "@fragment",
        _ => "@compute",
    };
    if !wgsl.contains(attribute) {
        out.end = End::Failed(0);
        out.at = pipeline
            .command
            .last()
            .map_or_else(String::new, |c| c.tool.clone());
        out.message = format!("the output has no {attribute}");
        return Ok(out);
    }
    // slangc writes the line ends of Windows into a file.
    out.wgsl_bytes = wgsl.bytes().filter(|b| *b != b'\r').count();
    let (raw, message) = validate(tools, shader, |_| wgsl.clone(), files)?;
    if raw.naga && pipeline.names {
        let module = naga::front::wgsl::parse_str(&wgsl).map_err(|e| format!("naga: {e}"))?;
        if is_plain_function(&module, &shader.entry) {
            out.end = End::Failed(0);
            out.at = pipeline.command[0].tool.clone();
            out.message = "the entry point is a plain function".to_string();
            return Ok(out);
        }
        out.entries = Some(module.entry_points.len());
    }
    out.raw = Some(raw);
    out.message = message;
    if raw.tint && wgsl.contains(OFF) {
        let lines = wgsl.lines().filter(|l| !l.starts_with(OFF));
        let checked = lines.collect::<Vec<_>>().join("\n");
        out.checked = Some(accepts(tools, shader, "tint", &checked, files)?);
    }
    if !(raw.naga && raw.tint) {
        let edited = validate(tools, shader, |validator| edit(&wgsl, validator), files)?;
        out.edited = Some(edited.0);
    } else {
        out.storage = storage(&wgsl, shader)?;
    }
    Ok(out)
}

/// The program did not know the entry point as one: it is a function that others can call.
fn is_plain_function(module: &naga::Module, entry: &str) -> bool {
    let mut functions = module.functions.iter();
    functions.any(|(_, f)| f.name.as_deref() == Some(entry))
}

/// The place of the entry point in the WGSL of a tool that gives it another name, or that
/// translates every entry point of the file. Nothing when more than one could be it.
pub fn entry_point(module: &naga::Module, shader: &Shader) -> Option<usize> {
    let own = entries_of_stage(module, &shader.stage);
    match own[..] {
        [only] => Some(only),
        _ => own
            .into_iter()
            .find(|e| module.entry_points[*e].name == shader.entry),
    }
}

/// The places of the entry points of one stage, in the order of the WGSL.
pub fn entries_of_stage(module: &naga::Module, stage: &str) -> Vec<usize> {
    let stage = match stage {
        "vertex" => naga::ShaderStage::Vertex,
        "pixel" => naga::ShaderStage::Fragment,
        _ => naga::ShaderStage::Compute,
    };
    let all = module.entry_points.iter().enumerate();
    all.filter(|(_, e)| e.stage == stage)
        .map(|(i, _)| i)
        .collect()
}

/// The largest need of the storage textures that the entry point uses.
fn storage(wgsl: &str, shader: &Shader) -> Result<Option<Storage>, String> {
    let module = naga::front::wgsl::parse_str(wgsl).map_err(|e| format!("naga: {e}"))?;
    let info = validate_module(&module)?;
    let entries = match entry_point(&module, shader) {
        Some(own) => own..own + 1,
        None => 0..module.entry_points.len(),
    };
    let needs = module
        .global_variables
        .iter()
        .filter_map(|(handle, global)| {
            let naga::TypeInner::Image { class, .. } = module.types[global.ty].inner else {
                return None;
            };
            match class {
                naga::ImageClass::Storage { format, access } => entries
                    .clone()
                    .any(|e| !info.get_entry_point(e)[handle].is_empty())
                    .then(|| need(format, access)),
                _ => None,
            }
        });
    Ok(needs.max())
}

/// The table "Plain color formats" of the WebGPU specification.
fn need(format: naga::StorageFormat, access: naga::StorageAccess) -> Storage {
    use naga::StorageFormat::*;
    let both = access.contains(naga::StorageAccess::LOAD | naga::StorageAccess::STORE);
    match format {
        R32Float | R32Sint | R32Uint => Storage::Core,
        R8Unorm | R8Uint | R8Sint | R16Uint | R16Sint | R16Float if both => Storage::Feature,
        Rgba8Unorm | Rgba8Uint | Rgba8Sint | Rgba16Uint | Rgba16Sint | Rgba16Float | Rgba32Uint
        | Rgba32Sint | Rgba32Float => match both {
            true => Storage::Feature,
            false => Storage::Core,
        },
        _ if both => Storage::Never,
        Rgba8Snorm | Rg32Uint | Rg32Sint | Rg32Float => Storage::Core,
        _ => Storage::Feature,
    }
}

/// The start of a directive that turns off a check.
const OFF: &str = "diagnostic(off,";

/// Changes only directives, the same way for every pipeline: the ones of the uniformity
/// checks, and `enable subgroups;`, which naga 31 rejects and Tint needs.
fn edit(wgsl: &str, validator: &str) -> String {
    let subgroups = wgsl.contains("subgroup");
    let mut out = String::new();
    if subgroups && validator == "tint" && !wgsl.contains("enable subgroups;") {
        out += "enable subgroups;\n";
    }
    if subgroups && validator == "tint" && !wgsl.contains("subgroup_uniformity") {
        out += "diagnostic(off, subgroup_uniformity);\n";
    }
    if !wgsl.contains("derivative_uniformity") {
        out += "diagnostic(off, derivative_uniformity);\n";
    }
    match validator {
        "naga" => out + &wgsl.replacen("enable subgroups;", "", 1),
        _ => out + wgsl,
    }
}

/// Runs both validators. The text is the message of the first one that rejects the WGSL.
fn validate(
    tools: &Tools,
    shader: &Shader,
    wgsl: impl Fn(&str) -> String,
    files: &Files,
) -> Result<(Verdict, String), String> {
    let mut message_text = String::new();
    let mut check = |tool: &str| {
        let good = accepts(tools, shader, tool, &wgsl(tool), files)?;
        if !good && message_text.is_empty() {
            message_text = format!("{tool}: {}", message(shader, files));
        }
        Ok::<_, String>(good)
    };
    let verdict = Verdict {
        naga: check("naga")?,
        tint: check("tint")?,
    };
    Ok((verdict, message_text))
}

fn accepts(
    tools: &Tools,
    shader: &Shader,
    validator: &str,
    wgsl: &str,
    files: &Files,
) -> Result<bool, String> {
    let own = Files {
        wgsl: files.dir.join(format!("check-{validator}.wgsl")),
        ..files.clone()
    };
    std::fs::write(&own.wgsl, wgsl).map_err(|e| format!("cannot write the WGSL: {e}"))?;
    let mut validators = tools.manifest.validator.iter();
    let command = validators
        .find(|v| v.tool == validator)
        .ok_or("no validator")?;
    let done = tools.run(command, shader, "", &own, LIMIT)?;
    Ok(done.end == End::Success)
}

/// The first error in the log and the lines after it, without the folders of this computer.
fn message(shader: &Shader, files: &Files) -> String {
    let bytes = std::fs::read(&files.log).unwrap_or_default();
    let mut text = String::from_utf8_lossy(&bytes).replace('\\', "/");
    let mut dirs: Vec<&Path> = shader.include_dirs.iter().map(PathBuf::as_path).collect();
    dirs.extend(shader.path.parent());
    dirs.push(&files.dir);
    for dir in dirs {
        let dir = dir.display().to_string().replace('\\', "/");
        text = text.replace(&format!("{dir}/"), "");
    }
    let text = without_colors(&text);
    let noise = |l: &&str| l.is_empty() || *l == "|" || l.starts_with('[') && l.contains(" WARN ");
    let lines: Vec<&str> = text.lines().map(str::trim).filter(|l| !noise(l)).collect();
    let words = ["error", "panicked", "invalid", "unsupported"];
    let first = lines.iter().position(|l| {
        let line = l.to_lowercase();
        words.iter().any(|w| line.contains(w)) && !line.starts_with("could not parse")
    });
    let lines = &lines[first.unwrap_or(0)..];
    lines
        .iter()
        .take(3)
        .map(|l| without_folders(l))
        .collect::<Vec<_>>()
        .join(" / ")
        .chars()
        .take(300)
        .collect()
}

/// The text without the escape codes for colors.
fn without_colors(text: &str) -> String {
    let mut parts = text.split("\x1b[");
    let mut out = parts.next().unwrap_or_default().to_string();
    for part in parts {
        out += part.split_once('m').map_or("", |(_, rest)| rest);
    }
    out
}

/// The line with only the file name of each absolute path.
fn without_folders(line: &str) -> String {
    let words = line.split(' ').map(|word| match word.find(":/") {
        Some(at) if at > 0 && !word.contains("://") => {
            format!(
                "{}{}",
                &word[..at - 1],
                word.rsplit('/').next().unwrap_or_default()
            )
        }
        _ => word.to_string(),
    });
    words.collect::<Vec<_>>().join(" ")
}

/// One line for each pipeline, with the shaders that both validators accept.
fn print(totals: &[Total]) {
    println!(
        "| pipeline | group | shaders | strict | adapted | adapted, % | mean of the projects, % |"
    );
    println!("| --- | --- | ---: | ---: | ---: | ---: | ---: |");
    for t in totals {
        let (strict, adapted) = (&t.rates["strict both"], &t.rates["adapted both"]);
        println!(
            "| {} | {} | {} | {} | {} | {:.1} | {:.1} |",
            t.tool,
            t.group,
            strict.shaders,
            strict.accepted,
            adapted.accepted,
            adapted.percent,
            adapted.projects
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tools::Manifest;
    use crate::totals::Rate;

    #[test]
    fn a_message_has_no_folder_and_no_color() {
        assert_eq!(without_colors("\x1b[1m\x1b[31merror\x1b[0m: x"), "error: x");
        let line = "panicked at C:/Users/a/naga-31.0.1/src/mod.rs:3189:21:";
        assert_eq!(without_folders(line), "panicked at mod.rs:3189:21:");
        let line = "see https://example.org/a/b";
        assert_eq!(without_folders(line), line);
    }

    fn compute(entry: &str) -> Shader {
        Shader::of_file(PathBuf::new(), entry, "compute", "hlsl-2021")
    }

    #[test]
    fn the_entry_point_is_found_by_its_stage_and_then_its_name() {
        let entry = |names: &[&str], own: &str| {
            let mut wgsl = "@fragment fn first() {}\n".to_string();
            for name in names {
                wgsl += &format!("@compute @workgroup_size(1) fn {name}() {{}}\n");
            }
            let module = naga::front::wgsl::parse_str(&wgsl).unwrap();
            entry_point(&module, &compute(own)).map(|e| module.entry_points[e].name.clone())
        };
        assert_eq!(
            entry(&["compute_main"], "Own").as_deref(),
            Some("compute_main")
        );
        assert_eq!(entry(&["Other", "Own"], "Own").as_deref(), Some("Own"));
        assert_eq!(entry(&["Other", "Third"], "Own"), None);
        assert_eq!(entry(&[], "first"), None);
    }

    #[test]
    fn a_name_in_only_needs_a_program() {
        let manifest = Manifest::read().unwrap();
        let ready = || manifest.pipeline.iter().take(2).collect::<Vec<_>>();
        let names = |only: &[&str]| {
            let only: Vec<String> = only.iter().map(|n| n.to_string()).collect();
            chosen(ready(), &only).map(|p| p.len())
        };
        assert_eq!(names(&[]), Ok(2));
        assert_eq!(names(&["slang"]), Ok(1));
        assert!(names(&["slang", "slangg"]).is_err());
        // It is in the manifest, but its program is not here.
        assert!(names(&["oneshader"]).is_err());
    }

    #[test]
    fn a_pipeline_has_one_held_out_run_with_the_same_shaders() {
        let rate = Rate {
            shaders: 2,
            ..Default::default()
        };
        let first = Total {
            tool: "wgslift".to_string(),
            group: "d3d9".to_string(),
            rates: [("strict both".to_string(), rate)].into(),
            ..Default::default()
        };
        let first = Holdout {
            all: vec![first],
            unshared: Vec::new(),
        };
        let manifest = Manifest::read().unwrap();
        let pipelines: Vec<&Pipeline> = manifest.pipeline.iter().collect();
        assert!(no_second_run(&pipelines, &first).is_err());
        assert!(no_second_run(&pipelines[1..], &first).is_ok());

        let listed = |file: &str, language: &str| Listed {
            id: file.to_string(),
            language: language.to_string(),
            ..compute("Own").listed()
        };
        let mut now = vec![listed("a", "d3d9"), listed("b", "d3d9")];
        now[0].file = "a.hlsl".to_string();
        assert!(same_shaders(&first.all, &now).is_ok());
        assert!(same_shaders(&first.all, &now[1..]).is_err());
        now.push(listed("c", "hlsl-2021"));
        assert!(same_shaders(&first.all, &now).is_err());
        assert!(same_shaders(&first.unshared, &[]).is_ok());
    }

    #[test]
    fn a_renamed_entry_point_is_no_plain_function() {
        let wgsl = "fn Own() {}\n@compute @workgroup_size(1) fn compute_main() { Own(); }";
        let module = naga::front::wgsl::parse_str(wgsl).unwrap();
        assert!(is_plain_function(&module, "Own"));
        assert!(!is_plain_function(&module, "compute_main"));
    }

    #[test]
    fn the_largest_need_of_the_used_storage_textures_counts() {
        let need = |textures: &[&str]| {
            let (mut wgsl, mut body) = (String::new(), String::new());
            for (i, texture) in textures.iter().enumerate() {
                wgsl +=
                    &format!("@group(0) @binding({i}) var t{i}: texture_storage_2d<{texture}>;\n");
                body += &format!("_ = textureDimensions(t{i});\n");
            }
            // The last one is not used.
            wgsl += "@group(1) @binding(0) var u: texture_storage_2d<rg32float, read_write>;\n";
            let wgsl = format!("{wgsl}@compute @workgroup_size(1) fn main() {{ {body} }}");
            storage(&wgsl, &compute("main"))
        };
        assert_eq!(need(&[]), Ok(None));
        let mut textures = vec![
            "rgba32float, write",
            "rg32float, write",
            "r32uint, read_write",
        ];
        assert_eq!(need(&textures), Ok(Some(Storage::Core)));
        assert_eq!(need(&["rg16float, write"]), Ok(Some(Storage::Feature)));
        textures.push("rgba16float, read_write");
        assert_eq!(need(&textures), Ok(Some(Storage::Feature)));
        textures.push("rg32float, read_write");
        assert_eq!(need(&textures), Ok(Some(Storage::Never)));
    }

    #[test]
    fn an_edit_changes_only_directives() {
        let wgsl = "enable subgroups;\nfn f() { subgroupBarrier(); }";
        assert!(!edit(wgsl, "naga").contains("enable"));
        assert_eq!(edit(wgsl, "tint").matches("enable subgroups;").count(), 1);
        assert!(edit("fn f() {}", "tint").ends_with("\nfn f() {}"));
    }
}
