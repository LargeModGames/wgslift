//! wgslift for a web page.

use wasm_bindgen::prelude::wasm_bindgen;
use wgslift::{Bindings, Options, Stage};

/// Translates `source` and returns JSON with `wgsl` and `reflection`. An error in the
/// shader is an exception with the messages as its text.
#[wasm_bindgen]
pub fn translate(source: &str, stage: &str, entry: &str) -> Result<String, String> {
    let options = Options {
        stage: match stage {
            "vertex" => Stage::Vertex,
            "fragment" => Stage::Fragment,
            "compute" => Stage::Compute,
            other => return Err(format!("unknown stage `{other}`")),
        },
        entry_point: entry.to_string(),
        // Two stages of one pipeline find a resource at the place of its `register(...)`.
        bindings: Bindings::Registers(Default::default()),
        ..Default::default()
    };
    let output = wgslift::translate("shader.hlsl", source, options).map_err(|e| e.to_string())?;
    let result = serde_json::json!({ "wgsl": output.wgsl, "reflection": output.reflection });
    Ok(result.to_string())
}
