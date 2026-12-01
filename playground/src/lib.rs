//! The browser playground: wgslift compiled to WebAssembly.

use wasm_bindgen::prelude::wasm_bindgen;
use wgslift::{Dialect, Options, Stage};

/// Translates `source` and returns JSON with `wgsl`, `reflection`, `diagnostics`
/// and `naga`: the naga validation error, or null when naga accepts the WGSL.
#[wasm_bindgen]
pub fn translate(source: &str, entry: &str, modern: bool, vertex: bool) -> String {
    let options = Options {
        stage: if vertex {
            Stage::Vertex
        } else {
            Stage::Fragment
        },
        entry_point: entry.to_string(),
        dialect: if modern {
            Dialect::modern()
        } else {
            Dialect::d3d9_legacy()
        },
        loop_limit: Some(100_000),
        ..Default::default()
    };
    let result = match wgslift::translate("shader.hlsl", source, options) {
        Ok(output) => {
            let naga = validate(&output.wgsl).err();
            serde_json::json!({
                "wgsl": output.wgsl,
                "reflection": output.reflection,
                "diagnostics": output.diagnostics.iter()
                    .map(|d| d.display(&output.files).to_string())
                    .collect::<Vec<_>>(),
                "naga": naga,
            })
        }
        Err(failed) => serde_json::json!({
            "wgsl": null,
            "reflection": null,
            "diagnostics": failed.diagnostics.iter()
                .map(|d| d.display(&failed.files).to_string())
                .collect::<Vec<_>>(),
            "naga": null,
        }),
    };
    result.to_string()
}

fn validate(wgsl: &str) -> Result<(), String> {
    let module = naga::front::wgsl::parse_str(wgsl).map_err(|e| e.emit_to_string(wgsl))?;
    naga::valid::Validator::new(
        naga::valid::ValidationFlags::all(),
        naga::valid::Capabilities::default(),
    )
    .validate(&module)
    .map(|_| ())
    .map_err(|e| e.emit_to_string(wgsl))
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_shader_translates_to_valid_wgsl() {
        let json = super::translate(
            "float4 main(float2 uv : TEXCOORD0) : COLOR0 { return uv.xyxy; }",
            "main",
            false,
            false,
        );
        let value: serde_json::Value = serde_json::from_str(&json).unwrap();
        assert!(value["wgsl"].as_str().unwrap().contains("@fragment"));
        assert!(value["naga"].is_null(), "{json}");
    }

    #[test]
    fn an_error_comes_back_as_a_diagnostic() {
        let json = super::translate("float4 main() : COLOR0 { return x; }", "main", true, false);
        let value: serde_json::Value = serde_json::from_str(&json).unwrap();
        assert!(value["wgsl"].is_null());
        assert!(
            value["diagnostics"][0]
                .as_str()
                .unwrap()
                .contains("unknown name")
        );
    }
}
