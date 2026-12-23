# Bindings and reflection

`Output::reflection` and the file of `--reflect` say what the host has to create and bind:
every buffer, texture and sampler that the entry point uses, the inputs and outputs, and what
the device needs. A resource that the entry point does not use is not in the list, and not in
the WGSL.

- [Where a resource is bound](#where-a-resource-is-bound)
- [The kinds of bindings](#the-kinds-of-bindings)
- [What HLSL leaves open](#what-hlsl-leaves-open)
- [The JSON](#the-json)
- [Features and limits](#features-and-limits)

## Where a resource is bound

| `Options::bindings` | Command | The binding |
| --- | --- | --- |
| `Bindings::Packed` | `--bindings packed`, the default | 0, 1, 2 and so on, in the group `Options::group`. Good for one shader with its own bind group |
| `Bindings::Registers(shifts)` | `--bindings registers` | from `register(...)`: the same place in every shader that names the same register |
| `Bindings::Custom(function)` | | what your function returns |

Direct3D counts `b0`, `t0`, `s0` and `u0` apart, and a WebGPU bind group does not. So each class
of registers starts at another number, and `space1` is group 1:

| Class | Holds | Shift |
| --- | --- | --- |
| `b` | constant buffers | 0 |
| `t` | textures and read-only buffers | 100 |
| `s` | samplers | 300 |
| `u` | writable textures and buffers | 400 |
| `counter` | the counters of `AppendStructuredBuffer` and the others, with the number of the buffer | 500 |

<!-- file: places.hlsl -->
```hlsl
cbuffer Frame : register(b0) { float4 tint; };
Texture2D<float4> image : register(t2);
Texture2D<float4> mask : register(t0, space1);
SamplerState smooth_clamp : register(s0);

float4 main(float2 uv : TEXCOORD0) : SV_Target {
    return image.Sample(smooth_clamp, uv) * mask.Sample(smooth_clamp, uv).r * tint;
}
```

```sh
wgslift places.hlsl --bindings registers --validate
```

<!-- output -->
```wgsl
...
@group(0) @binding(0) var<uniform> Frame: Frame_buffer;
@group(0) @binding(102) var image: texture_2d<f32>;
@group(1) @binding(100) var mask: texture_2d<f32>;
@group(0) @binding(300) var smooth_clamp: sampler;
...
```

`--shift t=16 --shift s=32 --shift u=48`, or `RegisterShifts` in Rust, gives other numbers. By
default WebGPU allows binding numbers below 1000. Without a `register`, `[[vk::binding(3, 1)]]`
is binding 3 in group 1, and a resource without both takes the first free register.

Two resources in one place are an error.

## The kinds of bindings

| HLSL | `BindingKind` | `type` in the JSON |
| --- | --- | --- |
| `cbuffer`, `ConstantBuffer<T>`, `tbuffer`, global variables | `UniformBuffer` | `uniform-buffer` |
| `Buffer`, `StructuredBuffer`, `ByteAddressBuffer`, and their `RW` forms | `StorageBuffer` | `storage-buffer` |
| `Texture2D` and the others | `Texture` | `texture` |
| `RWTexture2D` and the others | `StorageTexture` | `storage-texture` |
| `SamplerState`, `SamplerComparisonState` | `Sampler` | `sampler` |
| the counter of an append, consume or counter buffer | `Counter` | `counter` |

- **Global variables** outside of a `cbuffer` are in a buffer with the name `$Globals`, as in
  Direct3D.
- **A counter** is a second buffer with the name of the first: 4 bytes that the host creates and
  resets.
- **An array of resources** gives one binding for each element, with an `arrayIndex`.
- **A Direct3D 9 sampler** gives a texture and a sampler with the same name.
- **`sampleType`** is `float` when the shader samples the texture. Its format must then allow
  filtering. A texture that the shader only loads has `unfilterable-float` and takes every float
  format. A texture that is compared has `depth`. For a layout that several shaders share, see
  [how to merge the entries](engine-integration.md#bind-groups-that-several-shaders-share).
- **`samplerType`** is `filtering`, `non-filtering` or `comparison`. WebGPU cannot filter a
  depth texture. So a sampler that reads the texture of a shadow map without a comparison is
  `non-filtering`, and the host creates it with `nearest`.
- **The HLSL does not name the format of a texture.** For a sampled `r32float` or `rgba32float`,
  turn on the feature `float32-filterable`, or use a point sampler and change the two layout
  entries to `unfilterable-float` and `non-filtering`. A depth buffer, such as `depth32float`, that
  the shader does not compare always needs that change.

## What HLSL leaves open

- **The format of an `RWTexture`.** The default holds each value exactly: `RWTexture2D<float4>` is
  `rgba32float`. `RWTexture2D<float2>` is `rg32float`, or `rgba32float` when the shader reads and
  writes it. Name another with `--format image=rgba8unorm`, `Options::texture_formats` or
  `[[vk::image_format("rgba8")]]`. `unorm` in the type also counts.
- **The `@location` between the stages.** The values take 0, 1, 2 and so on in the order of the
  source, so a pixel shader can leave out only the last values of the vertex shader. In `d3d9`,
  `TEXCOORDn` takes n and `COLORn` takes n + 8. When the two shaders declare something else, set
  the number in both with `--location NORMAL=3` or `Options::locations`.

A name that the shader does not have is ignored, so several shaders can share the options. The
reflection has the result: `inputs` and `outputs` with the semantic and the location.

## The JSON

`--reflect` writes the reflection with the words of WebGPU, so most values go into a
`GPUBindGroupLayoutEntry` as they are:

<!-- run: wgslift places.hlsl --bindings registers -o places.wgsl --reflect places.json -->
<!-- output: places.json -->
```json
{
  "version": 1,
  "stage": "fragment",
  "entryPoint": "main",
  "bindings": [
    {
      "name": "Frame",
      "arrayIndex": null,
      "group": 0,
      "binding": 0,
      "register": {
        "class": "b",
        "index": 0,
        "space": 0
      },
      "kind": {
        "type": "uniform-buffer",
        "size": 16,
        "members": [
          {
            "name": "tint",
            "offset": 0,
            "register": null,
            "default": null,
            "layout": {
              "size": 16,
              "type": "vector",
              "scalar": "float",
              "components": 4
            }
          }
        ]
      }
    },
    {
      "name": "image",
      "arrayIndex": null,
      "group": 0,
      "binding": 102,
      "register": {
        "class": "t",
        "index": 2,
        "space": 0
      },
      "kind": {
        "type": "texture",
        "dimension": "2d",
        "sampleType": "float",
        "multisampled": false
      }
    },
    {
      "name": "smooth_clamp",
      "arrayIndex": null,
      "group": 0,
      "binding": 300,
      "register": {
        "class": "s",
        "index": 0,
        "space": 0
      },
      "kind": {
        "type": "sampler",
        "samplerType": "filtering"
      }
    },
    {
      "name": "mask",
      "arrayIndex": null,
      "group": 1,
      "binding": 100,
      "register": {
        "class": "t",
        "index": 0,
        "space": 1
      },
      "kind": {
        "type": "texture",
        "dimension": "2d",
        "sampleType": "float",
        "multisampled": false
      }
    }
  ],
  "inputs": [
    {
      "name": "uv",
      "semantic": "TEXCOORD0",
      "location": 0,
      "builtin": null,
      "interpolation": null,
      "wgslType": "vec2<f32>"
    }
  ],
  "outputs": [
    {
      "name": "result",
      "semantic": "SV_Target",
      "location": 0,
      "builtin": null,
      "interpolation": null,
      "wgslType": "vec4<f32>"
    }
  ],
  "workgroupSize": null,
  "features": [],
  "limits": []
}
```

- `version` is 1. It changes when a program that reads the file could break. New fields can
  come without a new version, so ignore the ones that you do not know.
- `entryPoint` is the name in the WGSL. It is the HLSL name unless that is a word of WGSL.
- `default` in a member has the bytes of a value in the source, such as `float gain = 2;`. The
  WGSL does not apply it: the host writes it if it wants it.

In Rust, `Reflection` has the same content without `version` and `stage`. The feature `serde`
gives it `Serialize` and `Deserialize`.

## Features and limits

`features` lists the optional features of WebGPU that the shader needs, for example `subgroups`
for wave functions. `limits` lists each limit where the shader needs more than WebGPU promises.
Ask the adapter for them when you create the device. When it does not have one, the shader
cannot run there.
