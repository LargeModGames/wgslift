# Troubleshooting

- [The shader does not translate](#the-shader-does-not-translate)
- [WebGPU rejects the WGSL or the pipeline](#webgpu-rejects-the-wgsl-or-the-pipeline)
- [The picture is wrong](#the-picture-is-wrong)
- [Report it](#report-it)

## The shader does not translate

A message has the place in the HLSL, the reason, and often a way out:

<!-- file: count.hlsl -->
```hlsl
RWTexture2D<uint> counts : register(u0);

float4 main(float2 uv : TEXCOORD0) : SV_Target {
    InterlockedAdd(counts[uint2(uv * 64)], 1);
    return 1;
}
```

<!-- exit: 1 -->
```sh
wgslift count.hlsl
```

<!-- output -->
```text
count.hlsl:4:20: error: WGSL has no atomic operations on textures; use a buffer
    4 |     InterlockedAdd(counts[uint2(uv * 64)], 1);
      |                    ^^^^^^^^^^^^^^^^^^^^^^
```

| Message | What to do |
| --- | --- |
| no function `main` with an output that names its stage | The function has another name: give `--entry` and `--stage`. Or its output has no semantic such as `SV_Target`: add it, or give `--stage` |
| cannot find `common.hlsli` | Give the folder with `-I`, or an [`IncludeResolver`](engine-integration.md#includes) |
| unknown name, unknown type | Most often a macro that the engine defines: `-D NAME=1`. Also a wrong dialect |
| cannot find `UnityCG.cginc` | A Unity shader. wgslift has no files of Unity. Take the HLSL between `CGPROGRAM` and `ENDCG`, remove the include, and see the next row |
| unknown type `fixed4` | A Unity shader. Use `--dialect d3d11 -D fixed4=float4`, and write functions such as `UnityObjectToClipPos` with `mul` and a matrix of your own. In a `.shader` file, the HLSL is the text between `CGPROGRAM` and `ENDCG` |
| WebGPU has no resource arrays without a size | Give the array a size. Each element takes a binding |
| WGSL has no atomic operations on textures | Use an `RWStructuredBuffer<uint>` with `y * width + x` as the index |
| a struct with a resource is supported only as a local variable, a parameter or a result | Declare the texture and the sampler as globals, and put them in a local struct |
| `a` is not the same resource on every path to this place, or its index is not known here | After an `if`, a `?:` or a `switch`: sample each texture in its own branch and keep the color, or declare a global array of textures and compute the index. For an index: keep it in a variable of the block that uses the texture, and write `textures[index]` there |
| 16-bit and 64-bit values in buffers are not supported | Store a `uint` and unpack it with `f16tof32` or shifts. For 64 bits, store a `uint2` |
| a shift by 32 bits or more needs the upper half of a 64-bit integer | Keep both halves in a `uint2`. `AddUint64` adds such numbers |
| a vertex shader must write a float4 with the semantic SV_Position | The shader feeds a geometry or hull shader, or it is for Direct3D 9: `--dialect d3d9` |
| ... with the semantic SV_RenderTargetArrayIndex has no equivalent in WebGPU | Draw each layer in a pass of its own |
| ... are both @group(0) @binding(100) | Two resources name the same register. Rename one, or use `Bindings::Packed` |
| `float16_t` is 32-bit in WGSL, a warning | A 16-bit value gets more precision than in Direct3D, and a `double` less. Check code that depends on it |
| `Buffer<float4>` has 32 bits for each component in WGSL, a warning | WebGPU has no formats for buffers. Data of the view format `R32G32B32A32_FLOAT` needs no change. Convert data of another format, such as RGBA8, before you upload it |
| ... takes a free location, a warning | Set the location in both stages: [`--location`](reflection.md#what-hlsl-leaves-open) |

[features.md](features.md) lists what is missing, with the message for each.

## WebGPU rejects the WGSL or the pipeline

| What you see | Why, and what to do |
| --- | --- |
| naga: `enable subgroups` is not supported | The WGSL is for browsers. Use `--target naga` or `Target::Naga` |
| Chrome: `textureSample` must only be called from uniform control flow | `Uniformity::Keep` is set. Remove it, or use `SampleLevel` or `SampleGrad` in branches |
| Chrome: `workgroupBarrier` must only be called from uniform control flow | The barrier is in a branch or a loop that depends on a thread id, `groupshared` memory or a writable buffer. DXC accepts this, WebGPU does not. Change the source so that all threads reach the barrier |
| The binding type does not match, for a texture | The format cannot be filtered, such as `rgba32float`, and the layout says `float`. Turn on the feature `float32-filterable`, change the format, or [change the layout](reflection.md#the-kinds-of-bindings) |
| The vertex and the fragment shader do not fit together | They have other locations for one semantic. Give both shaders the same struct, or set `Options::locations` |
| A binding is missing | The pixel shader has other packed numbers than the vertex shader. Use `Bindings::Registers`, or a group for each stage |
| A limit or a feature is missing | Request what [`features` and `limits`](reflection.md#features-and-limits) list |
| Another error in the WGSL | A bug of wgslift. Please [report it](#report-it) |

## The picture is wrong

| What you see | Likely reason |
| --- | --- |
| Nothing is drawn, or the back sides are | Direct3D counts a clockwise triangle as front. WebGPU counts counterclockwise ones by default: set `frontFace` to `cw` |
| The geometry is distorted | The matrix order. The dialect is wrong, or the shader was compiled with `/Zpr` and needs `--pack-matrix row_major`: see [Matrices](layouts.md#matrices) |
| Black or white pixels that flicker | A NaN or infinity. For Direct3D 9 shaders use the dialect `d3d9`, and check a promise of `--input-limit` |
| Everything is blurred a little | The half-pixel offset of Direct3D 9: see [Half a pixel](direct3d9.md#half-a-pixel) |
| The colors are too dark or too light | The texture or the render target needs a format with `-srgb`, as in Direct3D |
| Values in a buffer are wrong | The buffer is too small, the host packs it by the rules of WGSL, or [the dialect](layouts.md#where-fxc-and-dxc-differ) is not the one of your compiler. Compare with the offsets in the [reflection](reflection.md) |

[Semantics](semantics.md) lists every known difference from Direct3D.

## Report it

Make the shader small: remove code until the problem goes away, and go one step back. Then use
the [form](https://github.com/LargeModGames/wgslift/issues/new?template=shader-fails.yml). For a
wrong value, the [conformance tool](testing.md#run-it-yourself) can compare a small shader with
Direct3D on your computer.
