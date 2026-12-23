# The command line

```sh
cargo install wgslift-cli
```

Without Rust, take the program for Linux, macOS or Windows from the
[releases](https://github.com/LargeModGames/wgslift/releases).

<!-- run: wgslift --help -->
<!-- output -->
```text
usage: wgslift [options] <input.hlsl>...

  <input.hlsl>               The HLSL file, or - for standard input

Shader
  --entry <name>             The entry point (default: main, or the only one)
  --stage <stage>            pixel, vertex or compute (default: from the source)
  --all-entries              Translate every entry point; needs --out-dir
  --dialect <dialect>        modern: HLSL 2021 as dxc reads it (default)
                             d3d11: shader models 4 and 5 as fxc reads them
                             d3d9: shader models 2 and 3 as fxc reads them
  --pack-matrix <order>      row_major or column_major (default: from the dialect)
  -D <name>[=<value>]        Define a macro
  -I <dir>                   Search a folder for #include files

Output
  -o <file>                  Write the WGSL here (default: standard output)
  --reflect <file>           Write the bindings, layouts and interface as JSON; - for standard output
  --out-dir <dir>            Write <input>.<entry>.wgsl and .json for each entry point here
  --depfile <file>           Write the files that were read, for make and ninja
  --diagnostics text|json    The form of errors and warnings on standard error
  --deny-warnings            Fail when there is a warning
  --validate                 Check the WGSL with naga

Bindings
  --group <n>                The first bind group (default: 0)
  --bindings <policy>        packed: 0, 1, 2 and so on (default)
                             registers: from register(...), with the shifts below
  --shift <class>=<n>        Add n to the registers b, t, s or u, or to a counter
  --location <semantic>=<n>  The @location of a semantic between stages
  --format <texture>=<fmt>   The format of an RWTexture, such as rgba8unorm

Code
  --target webgpu|naga       Who reads the WGSL (default: webgpu)
  --uniformity-check         Keep the check that derivatives run in uniform control flow
  --no-bounds-checks         Leave out the checks that give reads out of bounds a zero
  --input-limit <x>          Promise that no input is NaN or larger than x
  --loop-limit <n>           Stop all loops after n passes

  -h, --help                 Print this text
  -V, --version              Print the version

Exit codes: 0 done, 1 error in a shader, 2 wrong arguments, 3 a file cannot be read or
written, 4 naga rejects the WGSL
```

## One file

The examples on this page use this file, `bloom.hlsl`:

<!-- file: bloom.hlsl -->
```hlsl
#ifndef TAPS
#define TAPS 3
#endif

cbuffer Bloom : register(b0) {
    float2 direction;
    float threshold;
};

Texture2D<float4> image : register(t0);
SamplerState smooth_clamp : register(s0);

struct Varying {
    float4 position : SV_Position;
    float2 uv : TEXCOORD0;
};

Varying vs(uint id : SV_VertexID) {
    Varying v;
    v.uv = float2((id << 1) & 2, id & 2);
    v.position = float4(v.uv * float2(2, -2) + float2(-1, 1), 0, 1);
    return v;
}

float4 bright(Varying v) : SV_Target {
    float4 color = image.Sample(smooth_clamp, v.uv);
    return max(color - threshold, 0);
}

float4 blur(Varying v) : SV_Target {
    float4 sum = 0;
    for (int i = -TAPS; i <= TAPS; i++)
        sum += image.Sample(smooth_clamp, v.uv + i * direction);
    return sum / (2 * TAPS + 1);
}
```

Translate one entry point, and write the bindings as JSON:

```sh
wgslift bloom.hlsl --entry blur -D TAPS=5 -o blur.wgsl --reflect blur.json
```

The entry point is `main`, or the only one in the file. The stage comes from
`[shader("...")]`, `[numthreads]` or an output such as `SV_Target`. When that is not enough,
the message lists what to choose from:

<!-- exit: 1 -->
```sh
wgslift bloom.hlsl
```

<!-- output -->
```text
wgslift: bloom.hlsl has no entry point `main`; choose one with --entry: `vs` (vertex), `bright` (pixel), `blur` (pixel)
```

## Every entry point

```sh
wgslift bloom.hlsl --all-entries --out-dir shaders
```

This writes `shaders/bloom.vs.wgsl`, `shaders/bloom.vs.json` and the same for `bright` and
`blur`. `--out-dir` also takes several input files. The folder is created when it does not
exist. The names do not have the macros of `-D`, so give each variant a folder of its own.

By default each entry point counts its resources from 0, so a vertex and a pixel shader of one
pipeline can use one number for two resources. When the HLSL gives each resource its own register,
add `--bindings registers`. Without registers this is not enough: a `cbuffer A` that only the vertex
shader uses and a `cbuffer B` that only the pixel shader uses are both at binding 0. Then translate
each stage in a call of its own, the pixel shader with `--group 1`.

## In a pipe

`-` reads the source from the standard input, and without `-o` the WGSL goes to the standard
output. `--reflect -` writes the JSON to the standard output, and then the WGSL needs `-o`.

## Errors for a program

`--diagnostics json` writes one JSON object for each error or warning, each in its own line, to
the standard error:

<!-- file: broken.hlsl -->
```hlsl
float4 main(float2 uv : TEXCOORD0) : SV_Target {
    float3 color = uv;
    return float4(color, alpha);
}
```

<!-- exit: 1 -->
```sh
wgslift broken.hlsl --diagnostics json
```

<!-- output -->
```json
{"severity":"error","unsupported":false,"message":"cannot convert float2 to float3","file":"broken.hlsl","line":2,"column":20,"endLine":2,"endColumn":22}
{"severity":"error","unsupported":false,"message":"unknown name `alpha`","file":"broken.hlsl","line":3,"column":26,"endLine":3,"endColumn":31}
```

With `unsupported`, a build can tell a mistake in the shader (`false`) from HLSL that may be right,
but has no form in WebGPU or no translation yet (`true`). The exit code is 1 for both.

`file`, `line`, `column`, `endLine` and `endColumn` are `null` for a message without a place.
Lines and columns start at 1. The text of a message can change in each version.

## Exit codes

| Code | Meaning |
| --- | --- |
| 0 | done, perhaps with warnings |
| 1 | an error in a shader, or a warning with `--deny-warnings` |
| 2 | wrong arguments |
| 3 | a file cannot be read or written |
| 4 | naga rejects the WGSL, with `--validate`. This is a bug of wgslift: please [report it](https://github.com/LargeModGames/wgslift/issues/new?template=shader-fails.yml) |

With several inputs or entry points, the exit code is the highest of all. A shader that fails
writes no file, and the others are written.

## Options that need more words

- `--dialect`: [which one](dialects.md).
- `--bindings registers` and `--shift`: [where a resource is bound](reflection.md#where-a-resource-is-bound).
- `--reflect`: [the JSON](reflection.md#the-json).
- `--location` and `--format`: [what HLSL leaves open](reflection.md#what-hlsl-leaves-open). A name
  that the shader does not have is ignored, so several shaders can share the options.
- `--validate`: with naga 30, the version of wgpu 30.
- `--target naga`: for shaders with wave functions in wgpu, see [wgpu](wgpu.md#wave-functions).
- `--depfile`: [CMake and Ninja](build-scripts.md#cmake).
- `--no-bounds-checks`, `--input-limit`, `--loop-limit`:
  [options that change results](semantics.md#options-that-change-results). Loops that hold a
  barrier have a limit of their own, so the total can be twice `n`.
