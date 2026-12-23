#![no_main]

use libfuzzer_sys::fuzz_target;
use naga::valid::{Capabilities, ShaderStages, SubgroupOperationSet, ValidationFlags, Validator};
use wgslift::{Dialect, EntryPoint, Options, Target, entry_points, translate};

// A translation that succeeds must be WGSL that naga accepts.
fuzz_target!(|data: &[u8]| {
    let Ok(text) = std::str::from_utf8(data) else {
        return;
    };
    // The length chooses the dialect, so a seed is a plain HLSL file.
    let dialect = match data.len() % 3 {
        0 => Dialect::modern(),
        1 => Dialect::d3d11(),
        _ => Dialect::d3d9_legacy(),
    };
    let options = || Options {
        dialect: dialect.clone(),
        loop_limit: Some(1000),
        target: Target::Naga,
        ..Default::default()
    };
    let entries = entry_points("fuzz.hlsl", text, &mut options());
    for EntryPoint { name, stage, .. } in entries.unwrap_or_default() {
        let options = Options {
            stage,
            entry_point: name,
            ..options()
        };
        if let Ok(output) = translate("fuzz.hlsl", text, options) {
            check(&output.wgsl);
        }
    }
});

fn check(wgsl: &str) {
    let module = naga::front::wgsl::parse_str(wgsl)
        .unwrap_or_else(|e| panic!("{}\n{wgsl}", e.emit_to_string(wgsl)));
    let features = Capabilities::SUBGROUP
        | Capabilities::PRIMITIVE_INDEX
        | Capabilities::CLIP_DISTANCES
        | Capabilities::SHADER_FLOAT16_IN_FLOAT32
        | Capabilities::STORAGE_TEXTURE_16BIT_NORM_FORMATS;
    Validator::new(ValidationFlags::all(), Capabilities::default() | features)
        .subgroup_stages(ShaderStages::COMPUTE | ShaderStages::FRAGMENT)
        .subgroup_operations(SubgroupOperationSet::all())
        .validate(&module)
        .unwrap_or_else(|e| panic!("{}\n{wgsl}", e.emit_to_string(wgsl)));
}
