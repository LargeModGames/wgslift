@group(0) @binding(0) var<uniform> tint: vec4<f32>;
@group(0) @binding(1) var color: texture_2d<f32>;
@group(0) @binding(2) var soft: sampler;

struct Output {
    @location(0) a: vec4<f32>,
    @location(1) b: vec4<f32>,
}

@fragment
fn main(
    @builtin(position) pos: vec4<f32>,
    @location(1) p: vec3<f32>,
    @builtin(front_facing) front: bool,
) -> Output {
    return Output(textureSample(color, soft, p.xy) * tint, vec4<f32>(pos.xy, p.z, f32(front)));
}
