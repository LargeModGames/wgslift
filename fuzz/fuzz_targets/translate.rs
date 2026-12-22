#![no_main]

use libfuzzer_sys::fuzz_target;

// A translation that succeeds must be WGSL that naga accepts.
fuzz_target!(|data: &[u8]| {
    let Ok(text) = std::str::from_utf8(data) else {
        return;
    };
    let options = wgslift::Options {
        loop_limit: Some(1000),
        ..Default::default()
    };
    let Ok(output) = wgslift::translate("fuzz.hlsl", text, options) else {
        return;
    };
    let module = naga::front::wgsl::parse_str(&output.wgsl)
        .unwrap_or_else(|e| panic!("{}\n{}", e.emit_to_string(&output.wgsl), output.wgsl));
    naga::valid::Validator::new(
        naga::valid::ValidationFlags::all(),
        naga::valid::Capabilities::default() | naga::valid::Capabilities::SHADER_FLOAT16_IN_FLOAT32,
    )
    .validate(&module)
    .unwrap_or_else(|e| panic!("{}\n{}", e.emit_to_string(&output.wgsl), output.wgsl));
});
