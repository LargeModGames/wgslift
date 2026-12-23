# wgslift

Bring your HLSL shaders to WebGPU. wgslift compiles HLSL to WGSL, the shader language of
WebGPU. It is pure Rust and runs in your build, in your app or in the browser.

[![crates.io](https://img.shields.io/crates/v/wgslift.svg)](https://crates.io/crates/wgslift)
[![docs.rs](https://img.shields.io/docsrs/wgslift)](https://docs.rs/wgslift)
[![CI](https://github.com/LargeModGames/wgslift/actions/workflows/ci.yml/badge.svg)](https://github.com/LargeModGames/wgslift/actions/workflows/ci.yml)

**[Playground](https://largemodgames.github.io/wgslift/)** ·
[Guides](https://github.com/LargeModGames/wgslift/blob/main/docs/README.md) ·
[Examples](https://github.com/LargeModGames/wgslift/blob/main/examples/README.md) ·
[What works](https://github.com/LargeModGames/wgslift/blob/main/docs/features.md) ·
[Benchmarks](https://github.com/LargeModGames/wgslift/blob/main/docs/benchmarks.md) ·
[Differences from Direct3D](https://github.com/LargeModGames/wgslift/blob/main/docs/semantics.md)

[![Five demos: a black hole with a glowing disk, a spiral galaxy, the sea at sunset, rain on a window, and a coral](https://raw.githubusercontent.com/LargeModGames/wgslift/main/docs/images/demos.webp)](https://largemodgames.github.io/wgslift/)

Five demos of the playground. wgslift translates their HLSL to WGSL in the browser.

- **Your buffers stay as they are.** Each `cbuffer` keeps its Direct3D offsets, matrices keep
  their order, and the bindings can follow `register(...)`.
- **Compared with Direct3D.** The [conformance suite](https://github.com/LargeModGames/wgslift/blob/main/docs/testing.md)
  runs one shader through FXC or DXC, the HLSL compilers of Microsoft, and through wgslift on a
  GPU, and compares the values. 7 of 175 cases differ somewhere, and the page lists them.
- **One crate.** No C++ toolchain, no DLL and no SPIR-V in between. It also runs as WebAssembly.

wgslift is a young project with one author. The API can still change between releases.

## Try it

Paste a shader into the [playground](https://largemodgames.github.io/wgslift/#own). It translates
while you type, and your shader stays in the browser.

[![The playground in the Compare layout: HLSL on the left, the WGSL that wgslift makes from it in the middle, and the running shader on the right. A constant buffer and the WGSL struct made from it are highlighted.](https://raw.githubusercontent.com/LargeModGames/wgslift/main/docs/images/compare.webp)](https://largemodgames.github.io/wgslift/#e=lighting)

In Rust, after `cargo add wgslift`:

<!-- from: crates/wgslift/examples/quickstart.rs -->
```rust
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
```

On the command line:

<!-- unchecked: docs/cli.md runs these options -->
```sh
cargo install wgslift-cli
wgslift shader.hlsl -o shader.wgsl --reflect shader.json --validate
```

`--validate` checks the WGSL with naga, the shader compiler of wgpu. Without Rust, take the
program for Linux, macOS or Windows from the
[releases](https://github.com/LargeModGames/wgslift/releases).

[Getting started](https://github.com/LargeModGames/wgslift/blob/main/docs/getting-started.md)
has a shader and a complete program to copy.

## What works

| | |
| --- | --- |
| Stages | pixel, vertex and compute shaders |
| Language | shader models 2 to 6, HLSL 2021 with templates, methods and operators, and the preprocessor |
| Resources | textures, samplers, constant, structured, byte address and append buffers, `RWTexture`, arrays with a size |
| Compute | `groupshared`, barriers, atomics, wave and quad functions |
| Direct3D 9 | `tex2D`, `.fx` files, global uniforms, and the math rules of that time, such as 0 times infinity is 0 |

[features.md](https://github.com/LargeModGames/wgslift/blob/main/docs/features.md) has a row for
each feature, and a test checks every row.

## What does not

- **Stages and resources that WebGPU does not have:** geometry, hull, domain, mesh and ray
  tracing shaders, resource arrays without a size, and atomics on textures. The error says so.
- **Some HLSL that FXC or DXC accepts:** global structs with textures or buffers in them, values
  of an interface type, and 16-bit or 64-bit members in buffers. Outside of buffers, such
  numbers become 32-bit values, with a warning.
- **Formats of typed buffers.** WebGPU has none, so a `Buffer<float4>` becomes a storage buffer
  of 32-bit floats. Convert RGBA8 or other packed data before you upload it. A warning says so.
- **The uniformity check of WebGPU.** It rejects texture samples in a branch that only some
  pixels take. HLSL accepts them, with an undefined mip level, so the WGSL switches the check
  off. `--uniformity-check` keeps it.
- **The files of an engine.** A `.shader` file of Unity is not HLSL. Take out the text between
  `CGPROGRAM` and `ENDCG`, and
  [replace the helper functions of Unity](https://github.com/LargeModGames/wgslift/blob/main/docs/troubleshooting.md#the-shader-does-not-translate).
- **Free index checks.** As in Direct3D, a read outside of a buffer gives zero. The WGSL checks each
  index for that. In one of three measured compute shaders it ran 4 to 20 % slower than the WGSL of
  other tools. `--no-bounds-checks` takes away more than half of the difference.
- **A C interface.** Other languages start the command and read its JSON.

## An example

HLSL puts `color` at byte 4, right after `intensity`. WGSL would put it at byte 16. HLSL starts
each element of `weights` at a multiple of 16 bytes, where WGSL rejects the array or, with the
extension `uniform_buffer_standard_layout`, uses 4 bytes for each:

<!-- file: light.hlsl -->
```hlsl
cbuffer Light : register(b0) {
    float intensity;
    float3 color;
    float weights[3];
    float2x2 rotation;
};

float4 main(float2 uv : TEXCOORD0) : SV_Target {
    float2 p = mul(rotation, uv) * weights[1];
    return float4(color * intensity * (p.x + p.y), 1);
}
```

wgslift keeps the offsets of Direct3D, so the host uploads the same bytes as before:

```sh
wgslift light.hlsl -o light.wgsl --reflect light.json --validate
```

<!-- output: light.wgsl -->
```wgsl
...
struct Light_buffer {
    intensity_color: vec4<f32>,
    weights: array<vec4<f32>, 3>,
    rotation: array<vec4<f32>, 2>,
}

@group(0) @binding(0) var<uniform> Light: Light_buffer;
...
```

The reflection says where each value lies, for a host that fills buffers by name:

<!-- output: light.json -->
```json
...
{
  "name": "weights",
  "offset": 16,
  ...
  "layout": {
    "size": 36,
    "type": "array",
    "len": 3,
    "stride": 16,
...
```

## Use it with wgpu

The reflection has what a bind group layout needs. This is a part of a
[complete program](https://github.com/LargeModGames/wgslift/blob/main/examples/wgpu/src/main.rs):

<!-- from: examples/wgpu/src/main.rs -->
```rust
let ty = match &binding.kind {
    BindingKind::UniformBuffer { size, .. } => wgpu::BindingType::Buffer {
        ty: wgpu::BufferBindingType::Uniform,
        has_dynamic_offset: false,
        min_binding_size: wgpu::BufferSize::new(u64::from(*size)),
    },
```

There are guides for [wgpu](https://github.com/LargeModGames/wgslift/blob/main/docs/wgpu.md),
[Bevy](https://github.com/LargeModGames/wgslift/blob/main/docs/bevy.md),
[web pages](https://github.com/LargeModGames/wgslift/blob/main/docs/browser.md),
[build.rs, CMake, C++ and C#](https://github.com/LargeModGames/wgslift/blob/main/docs/build-scripts.md)
and [engines](https://github.com/LargeModGames/wgslift/blob/main/docs/engine-integration.md).

## Pick the dialect

| Your shaders | Library | Command |
| --- | --- | --- |
| Shader model 6, compiled with DXC | `Dialect::modern()`, the default | `--dialect modern` |
| Shader models 4 and 5, compiled with FXC | `Dialect::d3d11()` | `--dialect d3d11` |
| Shader models 2 and 3, `.fx` files with `tex2D` | `Dialect::d3d9_legacy()` | `--dialect d3d9` |

The wrong one can change the picture.
[Dialects](https://github.com/LargeModGames/wgslift/blob/main/docs/dialects.md) says how to tell.

## Numbers

How many shaders of other open-source projects each way translates. A shader counts when naga and
Tint, the WGSL compilers of wgpu and Chrome, both accept the result. Each way can use several sets
of flags, and the best one counts:

<!-- bench:summary -->
| from HLSL to WGSL with | held-out projects, 834 shaders | development projects, 2318 shaders |
| --- | ---: | ---: |
| wgslift | 58 % | 84 % |
| DXC + naga | 52 % | 70 % |
| DXC + Tint | 41 % | 74 % |
| Slang (SPIR-V) + Tint | 32 % | 53 % |
| Slang | 25 % | 41 % |
| glslang + naga | 24 % | 53 % |
| glslang + Tint | 23 % | 60 % |
| OneShader | 22 % | 43 % |
| CrossTL | 6 % | 17 % |

An application with wgpu needs only naga. Then the held-out rates are 58 % for wgslift and 56 % for DXC + naga. The projects
differ a lot: the 95 % intervals of the held-out column are 38 to 84 % for wgslift and 35 to 70 % for DXC + naga.
<!-- /bench:summary -->

DXC accepts all of these shaders. wgslift was improved with the development projects, so the
held-out column is the fair one. It leaves out shaders with the name of a development shader. This
run cannot say how certain the lead over DXC + naga is. Valid WGSL can still compute other values. The
[benchmark page](https://github.com/LargeModGames/wgslift/blob/main/docs/benchmarks.md) has the
speed, each project, the
[reasons for the rate of Slang](https://github.com/LargeModGames/wgslift/blob/main/docs/benchmarks.md#why-the-rate-of-slang-is-low),
and 26 small shaders whose results are compared with Direct3D.

Of 15,895 Direct3D 9 shaders in the MilkDrop presets
[Cream of the Crop](https://github.com/projectM-visualizer/presets-cream-of-the-crop), 15,892
translate to WGSL that naga accepts. Nobody compared the pictures.
[tidewarp](https://github.com/LargeModGames/tidewarp), a music visualizer engine by the same author,
translates such presets with wgslift 0.2 while it runs.

## When to use something else

- **You write new shaders for many graphics APIs.** Look at [Slang](https://shader-slang.org),
  a shading language with many targets. It also reads much existing HLSL and writes WGSL.
- **Your shaders need HLSL that wgslift refuses.** DXC reads more of the language. It writes
  SPIR-V, which Tint and naga translate to WGSL.
- **Your engine is written in .NET.** [OneShader](https://recursiveai.org/oneshader/) is an HLSL
  compiler in C# that also writes WGSL.

## Contributing

A shader that fails is the most useful report. There is a
[form](https://github.com/LargeModGames/wgslift/issues/new?template=shader-fails.yml) for it.
[CONTRIBUTING.md](https://github.com/LargeModGames/wgslift/blob/main/CONTRIBUTING.md) says how to
build and test, and [ROADMAP.md](https://github.com/LargeModGames/wgslift/blob/main/ROADMAP.md)
what comes next.

## License

Licensed under the [Apache License, Version 2.0](https://github.com/LargeModGames/wgslift/blob/main/LICENSE-APACHE)
or the [MIT license](https://github.com/LargeModGames/wgslift/blob/main/LICENSE-MIT), at your option.

Unless you explicitly state otherwise, any contribution intentionally submitted for inclusion in
the work by you, as defined in the Apache-2.0 license, shall be dual licensed as above, without
any additional terms or conditions.

wgslift is not affiliated with Microsoft. HLSL is the name of the language that it reads.
