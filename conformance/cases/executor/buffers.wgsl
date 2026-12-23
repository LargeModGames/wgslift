struct Item {
    position: array<f32, 3>,
    mass: f32,
    id: u32,
    speed: array<f32, 2>,
}

struct Settings {
    scale: f32,
    shift: vec3<i32>,
    turn: mat3x3<f32>,
    steps: array<vec4<f32>, 2>,
}

@group(0) @binding(0) var<storage, read> source: array<Item>;
@group(0) @binding(1) var<storage, read> raw: array<u32>;
@group(0) @binding(2) var<storage, read_write> moved: array<Item>;
@group(0) @binding(3) var<storage, read_write> words: array<u32>;
@group(1) @binding(0) var<uniform> settings: Settings;

@compute @workgroup_size(32)
fn main(@builtin(global_invocation_id) id: vec3<u32>) {
    let i = id.x;
    var item = source[i];
    let at = vec3<f32>(item.position[0], item.position[1], item.position[2]);
    // A column of the WGSL matrix holds a row of the HLSL matrix, as in the output of wgslift.
    let p = at * settings.turn * settings.scale + vec3<f32>(settings.shift);
    item.position = array<f32, 3>(p.x, p.y, p.z);
    item.mass += settings.steps[i & 1u].z;
    item.id += i;
    item.speed = array<f32, 2>(item.speed[1], item.speed[0]);
    moved[i] = item;
    words[i] = raw[i] ^ i;
}
