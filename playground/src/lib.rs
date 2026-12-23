//! The browser playground: wgslift compiled to WebAssembly.

use std::collections::BTreeMap;

use serde::Deserialize;
use serde_json::{Value, json};
use wasm_bindgen::prelude::wasm_bindgen;
use wgslift::reflection::{Feature, TextureFormat};
use wgslift::syntax::{self, Diagnostic, IncludeResolver, Severity, SourceFiles};

/// The files that `#include` finds: name and text.
#[derive(Deserialize, Default)]
struct Includes(BTreeMap<String, String>);

impl IncludeResolver for &Includes {
    fn resolve(&mut self, path: &str, _: bool, _: &str) -> Result<(String, String), String> {
        let name = path.trim_start_matches("./");
        let text = self.0.get(name);
        text.map(|text| (name.to_string(), text.clone()))
            .ok_or_else(|| format!("there is no file `{name}`"))
    }
}

#[derive(Deserialize)]
struct Settings {
    /// The name of the source in the messages.
    #[serde(default = "default_file")]
    file: String,
    #[serde(default)]
    files: Includes,
    #[serde(default)]
    defines: Vec<(String, String)>,
    #[serde(default)]
    group: u32,
    #[serde(default)]
    locations: Vec<(String, u32)>,
    stage: Stage,
    dialect: Dialect,
    entry: String,
    target: Target,
    bounds_checks: bool,
    loop_limit: Option<u32>,
    #[serde(default)]
    texture_formats: BTreeMap<String, TextureFormat>,
}

fn default_file() -> String {
    "shader.hlsl".to_string()
}

#[derive(Deserialize)]
#[serde(rename_all = "lowercase")]
enum Stage {
    Pixel,
    Vertex,
    Compute,
}

#[derive(Deserialize)]
#[serde(rename_all = "lowercase")]
enum Dialect {
    D3d9,
    D3d11,
    Modern,
}

#[derive(Clone, Copy, Deserialize, PartialEq)]
#[serde(rename_all = "lowercase")]
enum Target {
    WebGpu,
    Naga,
}

impl Settings {
    fn options<'a>(&self, target: Target, files: &'a mut &Includes) -> wgslift::Options<'a> {
        wgslift::Options {
            stage: match self.stage {
                Stage::Pixel => wgslift::Stage::Fragment,
                Stage::Vertex => wgslift::Stage::Vertex,
                Stage::Compute => wgslift::Stage::Compute,
            },
            entry_point: self.entry.clone(),
            dialect: self.dialect(),
            defines: self.defines.clone(),
            includes: Some(files),
            group: self.group,
            locations: self.locations.clone(),
            target: match target {
                Target::WebGpu => wgslift::Target::WebGpu,
                Target::Naga => wgslift::Target::Naga,
            },
            bounds_checks: self.bounds_checks,
            loop_limit: self.loop_limit,
            texture_formats: self.texture_formats.clone().into_iter().collect(),
            ..Default::default()
        }
    }

    fn dialect(&self) -> wgslift::Dialect {
        match self.dialect {
            Dialect::D3d9 => wgslift::Dialect::d3d9_legacy(),
            Dialect::D3d11 => wgslift::Dialect::d3d11(),
            Dialect::Modern => wgslift::Dialect::modern(),
        }
    }
}

/// The entry points that `source` names, as a JSON array of `name` and `stage`.
#[wasm_bindgen]
pub fn entry_points(settings: &str, source: &str) -> Result<String, String> {
    let settings: Settings = serde_json::from_str(settings).map_err(|e| e.to_string())?;
    let options = syntax::Options {
        defines: settings.defines.clone(),
        includes: Some(&mut &settings.files),
        fxc: settings.dialect().fxc,
        ..Default::default()
    };
    let parsed = syntax::parse(&settings.file, source, options);
    let list = wgslift::entry_points(&parsed.unit).into_iter().map(|e| {
        let stage = match e.stage {
            wgslift::Stage::Vertex => "vertex",
            wgslift::Stage::Compute => "compute",
            _ => "pixel",
        };
        json!({ "name": e.name, "stage": stage })
    });
    Ok(Value::from_iter(list).to_string())
}

/// Translates `source` with the JSON object `settings` and returns JSON: `wgsl` and
/// `reflection` (null after an error), `diagnostics`, the counts of `errors` and
/// `warnings`, `milliseconds` and `naga`, the error of the naga validation, or null.
#[wasm_bindgen]
pub fn translate(settings: &str, source: &str) -> Result<String, String> {
    let settings: Settings = serde_json::from_str(settings).map_err(|e| e.to_string())?;
    let run = |target| {
        let mut files = &settings.files;
        wgslift::translate(&settings.file, source, settings.options(target, &mut files))
    };
    let start = now();
    let result = run(settings.target);
    let milliseconds = now() - start;
    let (output, list, files) = match &result {
        Ok(output) => (Some(output), &output.diagnostics, &output.files),
        Err(failed) => (None, &failed.diagnostics, &failed.files),
    };
    let naga = output.and_then(|output| {
        // naga cannot read the `enable subgroups;` of the text for WebGPU.
        let same = settings.target == Target::Naga
            || !output.reflection.features.contains(&Feature::Subgroups);
        match same {
            true => validate(&output.wgsl).err(),
            false => validate(&run(Target::Naga).expect("the same source").wgsl).err(),
        }
    });
    let warnings = list
        .iter()
        .filter(|d| d.severity == Severity::Warning)
        .count();
    let json = json!({
        "wgsl": output.map(|o| &o.wgsl),
        "reflection": output.map(|o| &o.reflection),
        "diagnostics": diagnostics(list, files),
        "errors": list.len() - warnings,
        "warnings": warnings,
        "milliseconds": milliseconds,
        "naga": naga,
    });
    Ok(json.to_string())
}

/// The first 100 of them, errors before warnings. `start` and `length` count UTF-16
/// units, as JavaScript does.
fn diagnostics(list: &[Diagnostic], files: &SourceFiles) -> Vec<Value> {
    let one = |d: &Diagnostic| {
        let file = files.get(d.span.file).filter(|f| !f.name.starts_with('<'));
        let (line, column) = file.map(|f| f.line_column(d.span.start)).unzip();
        let before = file.and_then(|f| f.text.get(..d.span.start as usize));
        json!({
            "severity": match d.severity {
                Severity::Warning => "warning",
                _ => "error",
            },
            "unsupported": d.unsupported,
            "file": file.map(|f| &f.name),
            "line": line,
            "column": column,
            "start": before.map(|text| text.encode_utf16().count()),
            "length": files.text(d.span).encode_utf16().count(),
            "message": d.message,
            "rendered": d.render(files).to_string(),
        })
    };
    let (warnings, errors): (Vec<_>, Vec<_>) =
        list.iter().partition(|d| d.severity == Severity::Warning);
    errors
        .into_iter()
        .chain(warnings)
        .take(100)
        .map(one)
        .collect()
}

/// Checks the WGSL as `wgslift --validate` does.
fn validate(wgsl: &str) -> Result<(), String> {
    use naga::valid::{
        Capabilities, ShaderStages, SubgroupOperationSet, ValidationFlags, Validator,
    };

    let module = naga::front::wgsl::parse_str(wgsl).map_err(|e| e.emit_to_string(wgsl))?;
    let features = Capabilities::SUBGROUP
        | Capabilities::PRIMITIVE_INDEX
        | Capabilities::CLIP_DISTANCES
        | Capabilities::SHADER_FLOAT16_IN_FLOAT32
        | Capabilities::STORAGE_TEXTURE_16BIT_NORM_FORMATS;
    Validator::new(ValidationFlags::all(), Capabilities::default() | features)
        .subgroup_stages(ShaderStages::COMPUTE | ShaderStages::FRAGMENT)
        .subgroup_operations(SubgroupOperationSet::all())
        .validate(&module)
        .map(|_| ())
        .map_err(|e| e.emit_to_string(wgsl))
}

#[cfg(target_arch = "wasm32")]
#[wasm_bindgen]
extern "C" {
    #[wasm_bindgen(js_namespace = performance)]
    fn now() -> f64;
}

#[cfg(not(target_arch = "wasm32"))]
fn now() -> f64 {
    0.0
}

/// The shaders of the menu: name, title, stage, dialect and source.
const EXAMPLES: [(&str, &str, &str, &str, &str); 10] = [
    (
        "ripple",
        "Direct3D 9: effect with tex2D",
        "pixel",
        "d3d9",
        include_str!("../examples/ripple.hlsl"),
    ),
    (
        "lighting",
        "Direct3D 11: normal map and cbuffers",
        "pixel",
        "d3d11",
        include_str!("../examples/lighting.hlsl"),
    ),
    (
        "shadow",
        "Direct3D 11: shadow map comparison",
        "pixel",
        "d3d11",
        include_str!("../examples/shadow.hlsl"),
    ),
    (
        "shapes",
        "HLSL 2021: structs with methods",
        "pixel",
        "modern",
        include_str!("../examples/shapes.hlsl"),
    ),
    (
        "transform",
        "Vertex: matrices and instances",
        "vertex",
        "d3d11",
        include_str!("../examples/transform.hlsl"),
    ),
    (
        "image-filter",
        "Compute: image filter with RWTexture2D",
        "compute",
        "d3d11",
        include_str!("../examples/image-filter.hlsl"),
    ),
    (
        "prefix-sum",
        "Compute: groupshared and barriers",
        "compute",
        "d3d11",
        include_str!("../examples/prefix-sum.hlsl"),
    ),
    (
        "histogram",
        "Compute: buffers and Interlocked",
        "compute",
        "d3d11",
        include_str!("../examples/histogram.hlsl"),
    ),
    (
        "waves",
        "Compute: wave functions",
        "compute",
        "modern",
        include_str!("../examples/waves.hlsl"),
    ),
    (
        "errors",
        "Mistakes: how the diagnostics look",
        "pixel",
        "d3d11",
        include_str!("../examples/errors.hlsl"),
    ),
];

/// The examples as a JSON array.
#[wasm_bindgen]
pub fn examples() -> String {
    let list = EXAMPLES.map(|(name, title, stage, dialect, source)| {
        // A Git checkout on Windows can have CRLF, and a text area does not.
        let source = source.replace("\r\n", "\n");
        json!({ "name": name, "title": title, "stage": stage, "dialect": dialect, "source": source })
    });
    Value::from(list.to_vec()).to_string()
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    fn run(stage: &str, dialect: &str, change: Value, source: &str) -> Value {
        let mut settings = json!({
            "stage": stage, "dialect": dialect, "entry": "main", "target": "webgpu",
            "bounds_checks": true, "loop_limit": null,
        });
        let change = change.as_object().unwrap().clone();
        settings.as_object_mut().unwrap().extend(change);
        let json = super::translate(&settings.to_string(), source).unwrap();
        serde_json::from_str(&json).unwrap()
    }

    #[test]
    fn the_examples_translate_to_valid_wgsl() {
        for (name, _, stage, dialect, source) in super::EXAMPLES {
            let result = run(stage, dialect, json!({}), source);
            assert_eq!(
                result["wgsl"].is_null(),
                name == "errors",
                "{name}: {result}"
            );
            assert!(result["naga"].is_null(), "{name}: {result}");
        }
    }

    #[test]
    fn a_diagnostic_has_its_place_in_utf_16() {
        let source = "/* \u{1f600} */\nfloat4 main() : COLOR0 { /* \u{e9} */ return nope; }";
        let error = &run("pixel", "d3d9", json!({}), source)["diagnostics"][0];
        assert_eq!(error["severity"], "error");
        assert_eq!((&error["line"], &error["column"]), (&json!(2), &json!(41)));
        assert_eq!((&error["start"], &error["length"]), (&json!(49), &json!(4)));
        assert!(error["message"].as_str().unwrap().contains("nope"));
        assert!(error["rendered"].as_str().unwrap().contains("^^^^"));
    }

    #[test]
    fn an_error_comes_before_100_warnings() {
        let mut source: String = (0..110).map(|i| format!("float u{i} = {i};\n")).collect();
        source += "float4 main() : SV_Target { return u1 + nope; }";
        let result = run("pixel", "d3d11", json!({}), &source);
        assert_eq!(
            (&result["errors"], &result["warnings"]),
            (&json!(1), &json!(110))
        );
        assert_eq!(result["diagnostics"].as_array().unwrap().len(), 100);
        assert_eq!(result["diagnostics"][0]["severity"], "error");
        assert_eq!(result["diagnostics"][1]["severity"], "warning");
    }

    #[test]
    fn the_settings_reach_the_translator() {
        let source = "RWTexture2D<float4> image; Buffer<float> values;
            [numthreads(1, 1, 1)] void main(uint3 id : SV_DispatchThreadID)
            { for (uint i = 0; i < id.x; i++) image[id.xy] = WaveActiveSum(values[i]); }";
        let text = |change| {
            let result = run("compute", "modern", change, source);
            assert!(result["naga"].is_null(), "{result}");
            result["wgsl"].as_str().unwrap().to_string()
        };
        let plain = text(json!({}));
        assert!(plain.contains("enable subgroups;") && plain.contains("rgba32float"));
        assert!(plain.contains("arrayLength") && !plain.contains("loop_budget"));
        let changed = text(json!({
            "target": "naga", "bounds_checks": false, "loop_limit": 50,
            "texture_formats": { "image": "rgba8unorm" },
        }));
        assert!(!changed.contains("enable") && changed.contains("rgba8unorm"));
        assert!(!changed.contains("arrayLength") && changed.contains("loop_budget = 50u"));
    }

    #[test]
    fn a_message_names_the_file_that_it_is_in() {
        let change = |value| {
            json!({
                "file": "main.hlsl", "defines": [["VALUE", value]], "group": 2,
                "files": { "common.hlsli": "Texture2D t;\nfloat f() { return VALUE; }" },
            })
        };
        let source = "#include \"common.hlsli\"
            float4 main(float2 u : UV) : SV_Target { return t[u] * f(); }";
        let result = run("pixel", "modern", change("1"), source);
        assert!(result["wgsl"].as_str().unwrap().contains("@group(2)"));
        let error = &run("pixel", "modern", change("nope"), source)["diagnostics"][0];
        assert_eq!(
            (&error["file"], &error["line"]),
            (&json!("common.hlsli"), &json!(2))
        );
    }

    #[test]
    fn the_entry_points_are_listed() {
        let settings = json!({
            "stage": "pixel", "dialect": "modern", "entry": "main", "target": "webgpu",
            "bounds_checks": true,
        });
        let source = "[numthreads(1, 1, 1)] void a() {} float4 b() : SV_Target { return 1; }";
        let list = super::entry_points(&settings.to_string(), source).unwrap();
        let list: Value = serde_json::from_str(&list).unwrap();
        let expected = json!([
            { "name": "a", "stage": "compute" }, { "name": "b", "stage": "pixel" },
        ]);
        assert_eq!(list, expected);
    }

    #[test]
    fn a_feature_has_its_webgpu_name() {
        let source = "RWTexture2D<float4> image;
            [numthreads(1, 1, 1)] void main(uint3 id : SV_DispatchThreadID) { image[id.xy] = 1; }";
        let change = json!({ "texture_formats": { "image": "bgra8unorm" } });
        let result = run("compute", "d3d11", change, source);
        assert_eq!(
            result["reflection"]["features"],
            json!(["bgra8unorm-storage"])
        );
    }

    #[test]
    fn naga_checks_clip_distances() {
        let wgsl = "enable clip_distances;
            struct Output {
                @builtin(position) position: vec4<f32>,
                @builtin(clip_distances) clip: array<f32, 1>,
            }
            @vertex fn main() -> Output { return Output(); }";
        assert_eq!(super::validate(wgsl), Ok(()));
    }

    #[test]
    fn wrong_settings_are_an_error() {
        assert!(super::translate("{}", "").is_err());
    }
}
