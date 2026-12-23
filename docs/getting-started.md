# Getting started

To try one shader, paste it into the [playground](https://largemodgames.github.io/wgslift/#own).

## On the command line

```sh
cargo install wgslift-cli
```

Without Rust, take the program for Linux, macOS or Windows from the
[releases](https://github.com/LargeModGames/wgslift/releases).

Save this as `gray.hlsl`:

<!-- file: gray.hlsl -->
```hlsl
Texture2D<float4> image : register(t0);
SamplerState smooth_clamp : register(s0);

float4 main(float4 position : SV_Position, float2 uv : TEXCOORD0) : SV_Target {
    float3 color = image.Sample(smooth_clamp, uv).rgb;
    return float4(dot(color, float3(0.2126, 0.7152, 0.0722)).xxx, 1);
}
```

```sh
wgslift gray.hlsl --validate
```

<!-- output -->
```wgsl
diagnostic(off, derivative_uniformity);

@group(0) @binding(0) var image: texture_2d<f32>;
@group(0) @binding(1) var smooth_clamp: sampler;

fn main_1(position: vec4<f32>, uv: vec2<f32>) -> vec4<f32> {
    let color: vec3<f32> = textureSample(image, smooth_clamp, uv).xyz;
    return vec4<f32>(vec3<f32>(dot(color, vec3<f32>(0.2126f, 0.7152f, 0.0722f))), 1.0f);
}

struct FragmentInput {
    @builtin(position) position: vec4<f32>,
    @location(0) uv: vec2<f32>,
}

struct FragmentOutput {
    @location(0) result: vec4<f32>,
}

@fragment
fn main(input: FragmentInput) -> FragmentOutput {
    let result = main_1(vec4<f32>(input.position.xyz, 1.0f / input.position.w), input.uv);
    var output: FragmentOutput;
    output.result = result;
    return output;
}
```

`SV_Target` says that this is a pixel shader. `--validate` checks the WGSL with naga, the
shader compiler of wgpu.

An error has the place in the HLSL:

<!-- file: typo.hlsl -->
```hlsl
float4 main(float2 uv : TEXCOORD0) : SV_Target {
    return float4(uv, colour, 1);
}
```

<!-- exit: 1 -->
```sh
wgslift typo.hlsl
```

<!-- output -->
```text
typo.hlsl:2:23: error: unknown name `colour`
    2 |     return float4(uv, colour, 1);
      |                       ^^^^^^
```

Next: [all options](cli.md), or [a build script](build-scripts.md).

## In Rust

```sh
cargo add wgslift
```

<!-- from: crates/wgslift/examples/quickstart.rs -->
```rust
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
```

`Options` says what the source does not. These four matter most:

| Field | Default | Set it when |
| --- | --- | --- |
| `stage` | `Stage::Fragment` | it is a vertex or compute shader. [`entry_points`](engine-integration.md#entry-points-and-permutations) finds the stages in a file |
| `entry_point` | `main` | the function has another name |
| `dialect` | `Dialect::modern()` | the shader was written for FXC. See [Dialects](dialects.md) |
| `bindings` | `Bindings::Packed` | several shaders share a bind group. See [Bindings](reflection.md#where-a-resource-is-bound) |

Next: draw with it in [wgpu](wgpu.md), [Bevy](bevy.md) or [a web page](browser.md).
