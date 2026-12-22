struct Params {
    axis: vec2<i32>,
    radius: i32,
    weights: array<vec4<f32>, 9>,
}

@group(0) @binding(0) var<uniform> params: Params;
@group(0) @binding(1) var source: texture_2d<f32>;
@group(0) @binding(2) var target_: texture_storage_2d<rgba32float, write>;

@compute @workgroup_size(8, 8)
fn csFilter(@builtin(global_invocation_id) id: vec3<u32>) {
    let size = textureDimensions(source);
    if any(id.xy >= size) {
        return;
    }
    let pixel = vec2<i32>(id.xy);
    let last = vec2<i32>(size) - 1;
    var sum = textureLoad(source, pixel, 0) * params.weights[0].x;
    for (var i = 1; i <= params.radius; i++) {
        let low = max(pixel - i * params.axis, vec2(0));
        let high = min(pixel + i * params.axis, last);
        sum += (textureLoad(source, low, 0) + textureLoad(source, high, 0)) * params.weights[i].x;
    }
    textureStore(target_, pixel, sum);
}
