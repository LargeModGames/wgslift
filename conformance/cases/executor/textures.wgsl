@group(0) @binding(0) var plain: texture_2d<f32>;
@group(0) @binding(1) var layers: texture_2d_array<f32>;
@group(0) @binding(2) var vol: texture_3d<f32>;
@group(0) @binding(3) var sky: texture_cube<f32>;
@group(0) @binding(4) var depth: texture_depth_2d;
@group(0) @binding(5) var ids: texture_2d<u32>;
@group(0) @binding(6) var soft: sampler;
@group(0) @binding(7) var hard: sampler;
@group(0) @binding(8) var shadow: sampler_comparison;
@group(0) @binding(9) var<storage, read_write> result: array<vec4<f32>>;
@group(0) @binding(10) var<storage, read_write> texels: array<vec4<u32>>;

@compute @workgroup_size(8, 8)
fn main(@builtin(global_invocation_id) id: vec3<u32>, @builtin(local_invocation_index) i: u32) {
    let uv = (vec2<f32>(id.xy) + 0.5) / 5.0 - 0.3;
    result[i] = textureSampleLevel(plain, soft, uv, 0.75);
    result[i + 64u] = textureSampleLevel(plain, hard, uv, 1.0);
    result[i + 128u] = textureSampleLevel(layers, soft, uv, id.x % 3u, 0.0);
    result[i + 192u] = textureSampleLevel(vol, soft, vec3<f32>(uv, 0.4), 0.0);
    let z = select(-0.4, 0.4, (id.x & 1u) == 1u);
    result[i + 256u] = textureSampleLevel(sky, soft, vec3<f32>(uv - vec2<f32>(0.5, 0.43), z), 0.0);
    result[i + 320u] = vec4<f32>(textureSampleCompareLevel(depth, shadow, uv, 0.5));
    texels[i] = textureLoad(ids, id.xy, 0);
}
