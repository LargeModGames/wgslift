# Direct3D 9 effects

How to bring shaders of shader model 2 and 3, and `.fx` files, to WebGPU. Use the dialect
`d3d9`: [what it changes](dialects.md#d3d9).

<!-- file: glow.fx -->
```hlsl
float4x4 WorldViewProjection;
float2 TexelSize;
uniform float Strength = 1.5;

texture Scene;
sampler2D SceneSampler = sampler_state {
    Texture = <Scene>;
    MinFilter = Linear;
    AddressU = Clamp;
};

struct Varying {
    float4 position : POSITION;
    float2 uv : TEXCOORD0;
};

Varying DrawVS(float4 position : POSITION, float2 uv : TEXCOORD0) {
    Varying v;
    v.position = mul(position, WorldViewProjection);
    v.uv = uv;
    return v;
}

float4 GlowPS(float2 uv : TEXCOORD0) : COLOR0 {
    float4 color = tex2D(SceneSampler, uv);
    color += tex2D(SceneSampler, uv + TexelSize) * Strength;
    return color;
}

technique Glow {
    pass P0 {
        VertexShader = compile vs_3_0 DrawVS();
        PixelShader = compile ps_3_0 GlowPS();
    }
}
```

```sh
wgslift glow.fx --dialect d3d9 --all-entries --out-dir out --validate
```

<!-- output: out/glow.GlowPS.wgsl -->
```wgsl
diagnostic(off, derivative_uniformity);

struct Uniforms {
    TexelSize: vec2<f32>,
    Strength: f32,
}

@group(0) @binding(0) var<uniform> uniforms: Uniforms;
@group(0) @binding(1) var SceneSampler_texture: texture_2d<f32>;
@group(0) @binding(2) var SceneSampler_sampler: sampler;

fn GlowPS_1(uv: vec2<f32>) -> vec4<f32> {
    var color: vec4<f32> = textureSample(SceneSampler_texture, SceneSampler_sampler, uv);
    let v: vec4<f32> = textureSample(SceneSampler_texture, SceneSampler_sampler, uv + uniforms.TexelSize);
    color = color + select(v * vec4<f32>(uniforms.Strength), vec4<f32>(0.0f), (v == vec4<f32>(0.0f)) | (vec4<f32>(uniforms.Strength) == vec4<f32>(0.0f)));
    return color;
}

struct FragmentInput {
    @location(0) uv: vec2<f32>,
}

struct FragmentOutput {
    @location(0) result: vec4<f32>,
}

@fragment
fn GlowPS(input: FragmentInput) -> FragmentOutput {
    let result = GlowPS_1(input.uv);
    var output: FragmentOutput;
    output.result = result;
    return output;
}
```

## Techniques and passes

wgslift reads techniques, passes and sampler states, but it gives them neither as WGSL nor in
the reflection. Your host has to know which functions form a pass, and set the blending, the
depth test, the filter and the address modes.

`--all-entries` finds the functions whose outputs name a stage: `POSITION` for a vertex shader,
`COLOR` or `DEPTH` for a pixel shader. For another function, use `--entry` and `--stage`.

## Uniforms

- All global variables that the entry point uses are in one uniform buffer, with the offsets of
  WGSL. There are no `cbuffer` rules. Direct3D 9 has registers and no bytes, so fill the buffer
  from the [reflection](reflection.md): it has the name, the offset and the layout of each one,
  and the `c` register when the source names it.
- **A matrix lies by rows**, also when the source does not say so. This is not the default of
  FXC, but it is how a host has a matrix that it gives to `ID3DXEffect::SetMatrix`. The source
  can say `column_major`, or use `--pack-matrix column_major` or `Dialect::column_major`.
- **A global with a value needs `uniform`.** `uniform float Strength = 1.5;` is in the buffer, and
  the reflection has the 1.5 as `default`, which the host writes. Without the word `uniform`, it
  becomes a constant, with the warning "the host cannot set this value; `uniform` makes it a
  parameter". In an effect file for Direct3D 9 it is a parameter also without the word.
- Two entry points can have different buffers, because each has only the uniforms that it uses.

## Samplers

A `sampler2D` becomes a texture and a sampler with the same name. The state in `sampler_state`
has no effect: set the filter and the address modes when you create the sampler.

## Half a pixel

Direct3D 9 puts the center of a pixel at a whole number, and WebGPU puts it at one half. Code
that shifts a full-screen quad by half a texel for this must not do so in WebGPU: remove the
shift. wgslift does not change positions. `VPOS` has the values of Direct3D 9.

## The math of old hardware

0 times infinity is 0 in Direct3D 9, and NaN in WGSL. wgslift prints a test where a product
could need it. When no input of your shader can be infinite or a NaN, promise a largest value:

```sh
wgslift glow.fx --dialect d3d9 --entry GlowPS --input-limit 65504 --validate
```

<!-- output -->
```wgsl
...
    color = color + (v * vec4<f32>(uniforms.Strength));
...
```

A wrong promise can bring a NaN back, which often shows as a black pixel.

## Preset shaders

A program that adds its own functions and uniforms in front of the shaders of its users can
give them as `Options::prelude`. `Options::predeclare` adds a declaration only when the source
uses its name and does not declare it.
[`examples/milkdrop_translate.rs`](../crates/wgslift/examples/milkdrop_translate.rs) does this
for the shaders of MilkDrop presets.
