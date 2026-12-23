# wgslift-conformance

Runs the same HLSL through a Direct3D compiler and through wgslift with wgpu, with
equal inputs, and compares the outputs value by value.

| Side | Compiler | Runs on |
| --- | --- | --- |
| `d3d9` | FXC, `ps_3_0` | Direct3D 9 |
| `d3d11` | FXC, `ps_5_0`, `vs_5_0` or `cs_5_0` | Direct3D 11 |
| `d3d12` | DXC, `ps_6_x`, `vs_6_x` or `cs_6_x` | Direct3D 12 |
| `wgpu-vulkan`, `wgpu-dx12` | wgslift, or a WGSL file | wgpu 30 |

The crate is not a member of the main workspace: the references need Windows, a GPU
and the Windows SDK.

## Run it

```sh
cd conformance
cargo run -- run cases
cargo run -- run cases/modern --filter matri --reference d3d12 --backend vulkan
cargo run -- show cases/d3d9/round_half.hlsl
cargo run -- fuzz --seed 5000 --count 2500 --dialect d3d9 --reduce --out found
```

`run` prints every pair of targets without a match, and a table with the number of
pairs in each class. `show` prints the WGSL, the diagnostics, both outputs and the
comparison of one case. `cargo run -- run` without a file lists every option.

The exit code of `run` is 1 after a `Mismatch` or `WgslInvalid`, 3 after an
`ExecutionError` or `Timeout`, 2 for wrong arguments and 0 otherwise. `Unsupported` and
`ReferenceRejects` do not change the exit code and are not a success: read the table.

- `WGSLIFT_DXC_DIR` is the folder of `dxcompiler.dll` and `dxil.dll`. The default is
  the newest Windows SDK. wgpu uses the same DXC on DirectX 12.
- `--images <folder>` writes a PNG of each target and a heatmap for each pair. Black is
  equal, blue is a difference inside the tolerance, and red to yellow is outside it.
- `--warp` uses the software adapter of Windows. Vulkan has none. Direct3D 9 then runs
  on Direct3D 12, where interpolated values differ in the last bits, so exact `d3d9`
  cases fail there. Trust `d3d9` results from a GPU only.
- `cargo test` needs no GPU. `cargo test --test cases -- --ignored` runs every case on
  the GPU, checks that only the known failures in `tests/cases.rs` fail, and does a
  short `fuzz` run.

## Classes

| Class | Meaning |
| --- | --- |
| `Match` | every value is inside the tolerance |
| `Mismatch` | at least one value is outside the tolerance |
| `Unsupported` | wgslift does not translate the shader; the text is its diagnostic |
| `ReferenceRejects` | FXC or DXC does not compile the shader |
| `WgslInvalid` | naga or wgpu does not accept the WGSL |
| `ExecutionError` | an API call failed, naga, DXC or the driver failed after wgpu accepted the WGSL, the device was lost, or a worker died |
| `Timeout` | the case took longer than `--timeout` |

## Read a mismatch

```text
Mismatch d3d9/round_half.hlsl: d3d9 - wgpu-vulkan
    16 of 128 values outside the tolerance, 20 with other bits, max 1056964609 ulp, max error 1e0, ...
    target0(16, 0).x: 1.0 and 0.0 (0x3f800000, 0x00000000, 1056964609 ulp)
```

The line names the pixel (or the buffer element) and the component. The first value is
from the left target, `d3d9`, the second from the right one; the bits follow. The
distance in ulp counts the floats between two values.

1. Look at a case with two references: when `d3d11 - d3d12` also differs, HLSL leaves
   the result open, or the two compilers follow other language versions.
2. Compare `wgpu-vulkan` with `wgpu-dx12`. When only one of them differs, the WGSL
   leaves the result to the implementation.
3. A difference of a few ulp is usually a fused multiply and add, or another
   approximation of a function. Give the case a tolerance and say why.
4. Run `show` and make the shader smaller until one operation is left.

## Find new differences

`fuzz` makes random programs, runs each one like a case, and prints a table of the
failures. A seed gives the same program for every `--reference` and `--backend`, until
the generator changes. A program that is left with one target does not run, and is not
in the count. `--reduce` makes each failure small and puts failures with the same small
program in one line; it stops after 20 seconds for each program. `--out` writes a case
file for each line, ready for `cases/`. About 2500 programs take a minute with 4 jobs.

| File | Part |
| --- | --- |
| `src/tree.rs` | the program: a tree with types, not text |
| `src/print.rs` | the HLSL text of a tree |
| `src/check.rs` | an interpreter that computes every pixel, and the rules |
| `src/generate.rs` | makes a tree from a seed |
| `src/reduce.rs` | cuts a tree while it fails in the same way |
| `src/fuzz.rs` | runs, sorts and groups the programs |

The interpreter knows the right output, so the table can say who is at fault. But two
references that agree with each other are always right: then the sides that differ from
them are at fault, and the interpreter needs a rule or a fix.

| Fault | Meaning |
| --- | --- |
| `Wgslift` | every wgpu backend is wrong, or wgslift or naga rejects the shader |
| `Backend` | one wgpu backend is wrong, or naga, DXC or the driver fails after wgpu accepted the WGSL |
| `Reference` | only FXC or DXC is wrong: it gives a wrong value, or rejects or breaks its own code |
| `Unknown` | a worker died or was too slow, so nobody knows which side it was |

A line names each side with a wrong value, or the reason that naga or a compiler gives.
For an `Unknown` line, run the seed again with `--backend none`: when the worker dies
again, FXC or DXC crashes. A `d3d9` program needs `--backend vulkan`, which leaves DXC
out. The exit code is the one of `run`, but a `Reference` line does not count.

**The rules.** `check::Rule` names everything that a program must not do, because HLSL
leaves it open or because FXC and DXC differ by right. The generator replaces the parts
that break a rule, and the reducer keeps only programs that follow all of them. When
`d3d11` and `d3d12` disagree on a new kind of program, fix the generator or add a rule.

**A loop always ends.** A loop is one node of the tree with a constant count of 1 to 16
and a counter that nothing in the body can write. A second condition stands behind `&&`
in parentheses, so it can only end the loop earlier. At most two loops are nested, also
through calls. Do not add a loop in another way: an endless loop resets the GPU.

**Exact numbers.** Most programs use integers and short binary fractions, so the result
is exact and the tolerance is 0. `--approximate` adds functions such as `sin` and
`pow` and longer fractions. The interpreter then carries the error that the Direct3D
rules allow through the program, and the largest error of the output is the tolerance.

**`SKIP`** in `src/generate.rs` lists what a reference, naga or a driver gets wrong. The
generator leaves it out, because it hides other failures. Remove the line when the fix is
out.

**Not generated yet:** compute features (group shared memory, atomics, barriers),
texture objects, samplers with filters and other textures than `sampler2D`, `tex2D` with
a level from derivatives, more than one render target and other shader inputs, `half`,
`double`, `min16float` and 64-bit types, `typedef`, `namespace`, templates and other
features of HLSL 2021, `const` locals, `static` variables in methods, initializer lists
inside others, arrays of arrays in uniforms, `packoffset`, `register`, struct inheritance,
array sizes and case labels from constant expressions, `for` loops with two counters,
`frexp` and a write to an element of a swizzle where the references differ, and `refract`,
`lit`, `dst`, `f16tof32`, `msad4` and the other intrinsics that `src/generate.rs` does not
name. Write a case by hand for these.

**Who is wrong?** When only one wgpu backend differs, run the program with `--integrated`.
A result that is right on the GPU of another vendor points to the driver, and the same
wrong result to naga.

## The case format

A case is an HLSL file. Lines that start with `//!` describe the inputs; `//! #` starts
a comment. A case needs `pixel` or `compute`; everything else has a default.

```hlsl
//! # A comment.
//! compute 2
//! buffer source: float4[64] = random(1,-10,10)
//! output result: float4[64] = 0
//! uniform scale: float = 0.5
//! tolerance ulp=1 abs=1e-5
```

| Directive | Meaning |
| --- | --- |
| `pixel 32x32 [targets=2]` | draw a full-screen triangle into RGBA32F targets |
| `compute 4 [2 [1]]` | dispatch this many thread groups, 4096 at most |
| `entry name` | the entry point, `main` by default |
| `dialect d3d9` | `modern` by default; it also selects the references |
| `reference d3d11 d3d12` | `d3d9` for the d3d9 dialect, else `d3d11 d3d12` |
| `hlsl 2018` | the language version for DXC, 2021 by default |
| `model 6_2` | the shader model for DXC, 6_0 by default |
| `define NAME=1` | a macro for every compiler |
| `fxc ieee` | FXC switches: `ieee`, `strict`, `legacy`, `od`, `o3` |
| `dxc -Gis` | arguments for DXC |
| `loops 1000` | wgslift's `loop_limit`, 65536 by default |
| `wgsl file.wgsl [entry]` | run this WGSL in place of the output of wgslift |
| `uniform name: float3x3 = 1 2 3 ...` | one uniform value; a matrix is given row by row |
| `buffer name: float4[64] = ...` | a buffer that the shader reads |
| `output name: {float3, uint}[16] = ...` | a buffer whose content is compared |
| `texture name: 2d 16x16 rgba8 [mips=3] = noise(1)` | a texture |
| `image name: 2d 16x16 rgba32f = solid(0,0,0,0)` | a texture that a compute shader writes, and whose content is compared |
| `sampler name: linear wrap [less_equal]` | `linear clamp` by default |
| `input TEXCOORD1: u(-1,1) v(0,4) 0.5 1` | one shader input: `u` goes from left to right, `v` from top to bottom |
| `vertex name 36 [instances=2]` | the vertex shader in the same file, and the draw: a list of triangles |
| `attribute POSITION0: float3[36] = ...` | a vertex buffer, after the `vertex` line |
| `tolerance [output:] exact` | the limits, for one output or for all |

A case with a `vertex` line draws its own triangles in place of the full-screen triangle,
without culling, blending or a depth buffer. Both shaders are translated, and they find each
other through the locations that wgslift gives to the semantics. The resources of the
vertex shader are in bind group 1. Such a case needs `d3d11` or `d3d12` as its reference.

Names are the names in the HLSL source. In the d3d9 dialect a texture and its sampler
both have the name of the `sampler2D`. A uniform can be a path: `light.color`,
`lights[1].color`. The offsets come from the reflection of each compiler, and a uniform
that the shader uses must have a value.

**Values** of uniforms and buffers are a list that repeats, or one generator:
`random(seed,low,high)`, `bits(seed)`, `index(start,step)`, `special` (zero, infinity,
NaN, denormals, the limits and more) or `special_outer`. Two buffers with `special` and
`special_outer` hold every pair. `0x7f800001` gives the bits of a value.

**Textures** are `1d`, `2d`, `3d` (`8x8x4`), `cube` (`8`) or `2darray` (`8x8x3`). The
formats are `rgba8`, `rgba16f`, `rgba32f`, `rg32f`, `r32f`, `rgba32u`, `rgba32i`, `r32u`,
`r32i` and `depth32f`. The content is `noise(seed)`, `range(seed,low,high)`, `gradient`,
`checker`, `special` or `solid(r,g,b,a)`. An element of an array has the name `t[0]`.

**Samplers** take `linear` or `point`, `wrap`, `clamp` or `mirror`, and for a comparison
sampler `less`, `less_equal`, `greater` or `greater_equal`.

**Tolerances** are `ulp=N`, `abs=X` and `rel=X`, and one of them is enough. `exact`, the
default, also sees the sign of zero; `ulp=0` does not. Integers must always be equal.
`nan=equal` accepts any two NaN values, `nan=bits` compares them, `nan=ignore` skips them.

**Loops need a real bound.** `loop_limit` stops only the output of wgslift. A loop that
does not end on the reference side makes Windows reset the GPU, for every program.

A hand-written WGSL file uses the names of the case for its bindings, and the members of
its uniform structs are the uniforms. As in the output of wgslift, a column of a WGSL
matrix holds a row of the HLSL matrix, so `mul(m, v)` is `v * m`.

## Use it from Rust

`examples/generated.rs` builds cases with `Case::pixel` and runs them in a `Pool`. The
workers of a pool are copies of the current program, so `main` must call `run_worker()`
first. A worker that hangs or dies ends one case, not the run.

Only `src/translate.rs` calls wgslift.
