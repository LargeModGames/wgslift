//! Translates a pixel shader and prints the WGSL and the bindings.

const HLSL: &str = "
cbuffer Tint : register(b0) { float4 color; };
Texture2D<float4> image : register(t0);
SamplerState smooth_clamp : register(s0);

float4 main(float2 uv : TEXCOORD0) : SV_Target {
    return image.Sample(smooth_clamp, uv) * color;
}
";

fn main() {
    match wgslift::translate("tint.hlsl", HLSL, wgslift::Options::default()) {
        Ok(output) => {
            println!("{}", output.wgsl);
            for b in &output.reflection.bindings {
                println!("{}: @group({}) @binding({})", b.name, b.group, b.binding);
            }
        }
        // Each message has the file, the line and the column.
        Err(failed) => eprint!("{failed}"),
    }
}

#[test]
fn it_translates() {
    let output = wgslift::translate("tint.hlsl", HLSL, Default::default()).unwrap();
    let names: Vec<_> = output.reflection.bindings.iter().map(|b| &b.name).collect();
    assert_eq!(names, ["Tint", "image", "smooth_clamp"]);
    main();
}
