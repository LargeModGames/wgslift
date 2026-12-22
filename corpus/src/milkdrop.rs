//! MilkDrop presets as a source: the wrapping rules are those of the example.

use std::path::Path;
use std::sync::{Arc, LazyLock};

use crate::adapter::{self, Input};
use crate::scan;
use crate::shaders::Shader;
use crate::sources::{Source, Stage};

#[path = "../../crates/wgslift/examples/milkdrop/mod.rs"]
mod rules;

static PREDECLARED: LazyLock<Vec<(String, String)>> = LazyLock::new(rules::predeclared);

pub fn shaders(source: &Arc<Source>, root: &Path, file: &str) -> Vec<Shader> {
    let Some(text) = adapter::read_text(&root.join(file)) else {
        return Vec::new();
    };
    rules::shaders_of(&text)
        .into_iter()
        .map(|(kind, shader)| {
            let shader = rules::until_last_brace(&shader);
            // A shader without a body stays as written, and wgslift reports it.
            let text = rules::wrap(kind, shader).unwrap_or_else(|_| shader.to_string());
            let toks = adapter::lex(&text);
            let words = toks.iter().map(|t| t.text.as_str());
            Shader {
                source: source.clone(),
                file: format!("{file} [{}]", kind.key()),
                model: "3_0".to_string(),
                dxc_args: Vec::new(),
                hash: scan::hash(["milkdrop"].into_iter().chain(words)),
                input: Input {
                    path: root.join(file),
                    text: text.into(),
                    generated: true,
                    entry: rules::ENTRY_POINT.to_string(),
                    stage: Stage::Pixel,
                    legacy: true,
                    defines: Vec::new(),
                    include_dirs: Vec::new(),
                    prelude: Some(rules::PRELUDE),
                    predeclare: &PREDECLARED,
                },
            }
        })
        .collect()
}
