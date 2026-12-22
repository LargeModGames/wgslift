//! Finds the shaders of the sources: one for each distinct file, entry point and
//! build.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use crate::adapter::{self, Input, Tok};
use crate::milkdrop;
use crate::pool::{self, Outcome};
use crate::scan;
use crate::sources::{Rule, Source, SourceKind, Stage};

/// The time that the entry search in one file may take.
const SCAN_LIMIT: Duration = Duration::from_secs(20);

/// The stub that goes before every file of a source.
const PRELUDE: &str = "prelude.hlsl";

/// One entry point of one file with one set of defines.
#[derive(Debug, Clone)]
pub struct Shader {
    pub source: Arc<Source>,
    /// The path in the source, with `/`.
    pub file: String,
    /// The shader model that the project uses, such as `5_0`.
    pub model: String,
    /// More arguments for the DXC reference compile.
    pub dxc_args: Vec<String>,
    pub input: Input,
    /// A hash of the preprocessed tokens and the entry point.
    pub hash: u128,
}

impl Shader {
    pub fn stage(&self) -> Stage {
        self.input.stage
    }

    /// The group in the shader model table.
    pub fn model_group(&self) -> &'static str {
        match self.model.split('_').next() {
            Some("1" | "2" | "3") => "SM 2-3",
            Some("4") => "SM 4",
            Some("5") => "SM 5",
            _ => "SM 6",
        }
    }
}

/// What the search in one file found.
struct Found {
    shaders: Vec<Shader>,
    /// Files without an entry point.
    empty: bool,
}

pub struct Discovery {
    pub shaders: Vec<Shader>,
    pub files: usize,
    /// Files without an entry point, most of them included by others.
    pub without_entry: Vec<(String, String)>,
    /// Shaders left out because the same tokens and entry point came before.
    pub duplicates: usize,
    /// Files whose scan panicked or did not end, with the reason.
    pub failed: Vec<(String, String)>,
    /// Sources that are not on this computer.
    pub missing: Vec<String>,
}

/// Finds and deduplicates the shaders. The development sources come first, so a
/// copy of a development shader in a held-out source is dropped, not kept.
pub fn discover(sources: &[Source], cache: &Path, jobs: usize) -> Discovery {
    let mut ordered: Vec<Arc<Source>> = sources.iter().cloned().map(Arc::new).collect();
    ordered.sort_by_key(|s| s.holdout);
    let mut items: Vec<(Arc<Source>, PathBuf, String)> = Vec::new();
    let mut missing = Vec::new();
    for source in &ordered {
        let Some(root) = source.root(cache) else {
            missing.push(source.name.clone());
            continue;
        };
        for file in source.shader_files(&root) {
            items.push((source.clone(), root.clone(), file));
        }
    }
    let names: Vec<(String, String)> = items
        .iter()
        .map(|(s, _, file)| (s.name.clone(), file.clone()))
        .collect();
    let results = pool::map(
        items,
        jobs,
        SCAN_LIMIT,
        |(source, root, file)| match source.kind {
            SourceKind::Git => scan_file(source, root, file),
            SourceKind::Milkdrop => {
                let shaders = milkdrop::shaders(source, root, file);
                Found {
                    empty: shaders.is_empty(),
                    shaders,
                }
            }
        },
    );
    let mut out = Discovery {
        files: names.len(),
        shaders: Vec::new(),
        without_entry: Vec::new(),
        duplicates: 0,
        failed: Vec::new(),
        missing,
    };
    let mut seen = HashSet::new();
    for (name, result) in names.into_iter().zip(results) {
        match result {
            Outcome::Done(found) => {
                if found.empty {
                    out.without_entry.push(name);
                }
                for shader in found.shaders {
                    if seen.insert(shader.hash) {
                        out.shaders.push(shader);
                    } else {
                        out.duplicates += 1;
                    }
                }
            }
            Outcome::Panic(message) => out.failed.push((name.0, format!("{}: {message}", name.1))),
            Outcome::Timeout => out.failed.push((name.0, format!("{}: timeout", name.1))),
        }
    }
    out
}

fn scan_file(source: &Arc<Source>, root: &Path, file: &str) -> Found {
    let path = root.join(file);
    let original: Arc<str> = adapter::read_text(&path).unwrap_or_default().into();
    // What the project puts around its files, written for this corpus.
    let stubs = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("stubs")
        .join(&source.name);
    let mut shaders = Vec::new();
    for rule in source.builds(file) {
        let defines = rule.build.define_pairs();
        let include_dirs: Vec<PathBuf> = rule
            .build
            .include_dirs
            .iter()
            .map(|dir| root.join(dir))
            .chain([stubs.clone()])
            .filter(|dir| dir.is_dir())
            .collect();
        let mut text = original.clone();
        if let Some(start) = &rule.remove {
            text = without_function(&text, start).into();
        }
        if stubs.join(PRELUDE).is_file() {
            text = format!("#include \"{PRELUDE}\"\n{text}").into();
        }
        let toks = adapter::expand(&path, &text, &defines, &include_dirs);
        for entry in entries(&rule, &toks, file) {
            let model = entry
                .model
                .or_else(|| rule.build.model.clone())
                .unwrap_or_else(|| "5_0".to_string());
            let words = toks.iter().map(|t| t.text.as_str());
            shaders.push(Shader {
                source: source.clone(),
                file: file.to_string(),
                dxc_args: rule.build.dxc_args.clone(),
                hash: scan::hash(
                    [entry.name.as_str(), entry.stage.name()]
                        .into_iter()
                        .chain(words),
                ),
                input: Input {
                    path: path.clone(),
                    generated: text != original,
                    text: text.clone(),
                    entry: entry.name,
                    stage: entry.stage,
                    model: model.as_bytes().first().map_or(5, |digit| digit - b'0'),
                    defines: defines.clone(),
                    include_dirs: include_dirs.clone(),
                    prelude: None,
                    predeclare: &[],
                },
                model,
            });
        }
    }
    Found {
        empty: shaders.is_empty(),
        shaders,
    }
}

/// Leaves out the function that starts with `start`, for example `void PS(`.
fn without_function(text: &str, start: &str) -> String {
    let Some(from) = text.find(start) else {
        return text.to_string();
    };
    let mut depth = 0;
    let end = text[from..].char_indices().find_map(|(i, c)| {
        depth += match c {
            '{' => 1,
            '}' => -1,
            _ => 0,
        };
        (c == '}' && depth == 0).then_some(from + i + 1)
    });
    format!("{}{}", &text[..from], &text[end.unwrap_or(text.len())..])
}

fn entries(rule: &Rule, toks: &[Tok], file: &str) -> Vec<scan::Entry> {
    let decls = scan::declarations(toks);
    if let (false, Some(stage)) = (rule.entries.is_empty(), rule.stage) {
        return rule
            .entries
            .iter()
            .filter(|name| {
                let mut functions = decls.iter().filter_map(|d| d.function.as_ref());
                functions.any(|f| f.name == **name)
            })
            .map(|name| scan::Entry {
                name: name.clone(),
                stage,
                model: None,
            })
            .collect();
    }
    let hint = rule.stage.or_else(|| scan::stage_of_file_name(file));
    let mut found = scan::entries(toks, &decls, hint);
    found.retain(|e| rule.stage.is_none_or(|s| s == e.stage));
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_removed_function_leaves_the_rest() {
        let text = "void VS() { if (a) { } }\nvoid PS() { { } }\nint x;";
        assert_eq!(
            without_function(text, "void VS("),
            "\nvoid PS() { { } }\nint x;"
        );
        assert_eq!(without_function(text, "void CS("), text);
    }
}
