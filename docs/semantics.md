# Semantics

How wgslift translates HLSL, and how close the result is to Direct3D. This page is for a
graphics programmer who compares a WGSL module with the HLSL that it came from.
[features.md](features.md) lists what works at all.

Each part of HLSL is in one of five classes:

1. [Exact](#exact): WGSL has an operation with the same result.
2. [Exact by emulation](#exact-by-emulation): WGSL has another rule, so wgslift prints a
   longer form that gives the result of Direct3D.
3. [Approximate](#approximate): the result can differ, and you choose by an option or by
   what you write.
4. [Unsupported](#unsupported): an error, or dropped.
5. [Undefined in HLSL](#undefined-in-hlsl): Direct3D promises nothing either.

"Exact" is about the operation, not about the last bit. Direct3D and WGSL both let a
compiler fuse, reorder and approximate float operations. The
[conformance suite](../conformance/README.md) compares results with FXC and DXC on
Direct3D, and names a tolerance where the last bits differ. Most of its cases use the dialects
`d3d9` and `modern`, and a few use `d3d11`.

The class depends on the dialect:

| Name on this page | `Dialect` | Reference |
| --- | --- | --- |
| `d3d9` | `d3d9_legacy()` | FXC, `vs_3_0` and `ps_3_0` |
| `d3d11` | `d3d11()` | FXC, shader models 4 and 5 |
| `modern` | `modern()`, the default | DXC, shader model 6, HLSL 2021 |

The WGSL on this page is shortened: `a`, `b` and `x` stand for expressions. An operand
that is not a name goes into a `let` first, so it runs once.

## Exact

These hold for all dialects that have the feature, except for infinities and NaNs in
`d3d9`: see the small differences under [Approximate](#approximate). WGSL leaves the result
open when an input is a NaN. In `d3d11` and `modern`, the conformance suite compares it for
`min`, `max`, `pow`, `lerp`, `smoothstep` and `fmod`, but not for the others, such as
`saturate`.

| HLSL | WGSL |
| --- | --- |
| `+ - *` on integers, `& \| ^ ~`, `<<`, `>>` | the same operators; both wrap, and both use the lower 5 bits of a shift |
| `+ - *` on floats, in `d3d11` and `modern` | the same operators |
| `<`, `<=`, `>`, `>=`, `==`, in `d3d11` and `modern` | the same operators, false for a NaN |
| `a % b` on floats, in `modern` | `a % b`, with the sign of `a` |
| `a / b`, `a % b` on ints with `b != 0` | the same operators; both truncate |
| `sin`, `cos`, `exp`, `exp2`, `floor`, `ceil`, `trunc`, `frac`, `min`, `max`, `step`, `saturate`, `cross`, `reflect` | the function with the same purpose |
| `lerp`, `mad`, `rcp` | `mix(a, b, x)`, `a * b + c`, `1.0 / x` |
| `round` in `d3d11` and `modern` | `round`: halves go to the even number. A constant in `d3d11` rounds them up, as FXC does |
| `mul(m, v)`, `mul(v, m)` | `*`, with the operands in the order that the layout of the matrix needs |
| `if`, `for`, `while`, `do`, `break`, `continue`, `discard`, `clip` | `if`, `loop`, `discard` |
| `Sample`, `SampleBias`, `SampleLevel`, `SampleGrad`, `Gather`, `tex2D`, `tex2Dlod` and the others | `textureSample`, `textureSampleBias`, `textureSampleLevel`, `textureSampleGrad`, `textureGather` |
| `SampleCmp`, `SampleCmpLevelZero` | `textureSampleCompare`, `textureSampleCompareLevel` |
| `InterlockedAdd` and the others on an int or a uint | `atomicAdd` and the others |
| `WaveActiveSum`, `WavePrefixSum`, `QuadReadAcrossX` and the others | `subgroupAdd`, `subgroupExclusiveAdd`, `quadSwapX` and the others |
| `SV_DispatchThreadID`, `SV_GroupID`, `SV_GroupThreadID`, `SV_GroupIndex` | the built-in values of a compute shader |

Direct3D and WebGPU have the same clip space, with a depth from 0 to 1, and the same
origin of a texture, at the top left. wgslift flips nothing.

## Exact by emulation

### Floats

| HLSL | Dialect | WGSL |
| --- | --- | --- |
| `a * b`, where 0 times infinity or NaN is 0 | `d3d9` | `select(a * b, 0.0, (a == 0.0) \| (b == 0.0))`, left out where a factor cannot be infinite |
| `a / b`, compiled as `a * rcp(b)` | `d3d9` | `select(a / b, 0.0, (a == 0.0) \| (abs(b) > 3.4028234e38))` |
| `dot`, `mul`, `normalize` | `d3d9` | the same tests for each product |
| `pow(x, y)` | `d3d9` | `select(pow(abs(x), y), 1.0, y == 0.0)` |
| `pow` with one constant integer exponent from -4 to 6, or 8 | all | multiplications, which keep the sign of the base |
| `sqrt`, `rsqrt`, `log`, `log2`, `log10` | `d3d9` | the function of `abs(x)` |
| `round` | `d3d9` | `floor(x + 0.5)`: halves go up |
| `fmod(a, b)` | all | `(q - trunc(q)) * b` with `q = a / b`, which rounds as Direct3D does. `%` rounds in another place |
| `a != b`, and a float as a condition | `d3d11`, `modern` | `!(a == b)`, which is true for a NaN also on Vulkan |
| `isnan`, `isinf`, `isfinite`, `isnormal` | `d3d11`, `modern` | tests of the bits, because WGSL compilers may assume that no NaN exists |
| `isnan`, `isfinite` | `d3d9` | `false` and `true`, as FXC compiles them |
| `frexp` | `d3d9` | `ceil(log2(abs(x)))` and a division |
| `frexp` | `d3d11`, `modern` | the bits of the exponent; the mantissa is not negative, as in FXC and DXC |
| `ldexp(x, e)` | all | `x * exp2(e)`, because `e` is a float |
| `clamp(x, low, high)` | all | `min(max(x, low), high)`, which gives `high` when `low` is above it |
| `smoothstep` | all | the formula with a test for equal edges, which make it a step |
| `lit` | all | `select` for each component, with `<` or `<=` as the compiler of the dialect |
| `f32tof16` | `d3d11`, `modern` | bit operations that round toward zero, because `pack2x16float` differs between back ends |
| An infinity or a NaN in a constant | `d3d11`, `modern` | a `bitcast` of a private variable, because WGSL has no such constant |
| An infinity or a NaN in a constant | `d3d9` | the largest float, or 0 |

### Integers

| HLSL | Dialect | WGSL |
| --- | --- | --- |
| `a / b`, `a % b` on uints | `d3d11`, `modern` | `select(a / b, 0xffffffff, b == 0)`, the result of Direct3D for 0. WGSL gives `a` and 0 |
| `sign` of a uint | all | `min(x, 1)` |
| Plain numbers such as `1 << 31` | all | folded with 32 bits in `d3d9` and `d3d11`, as in FXC, and with 64 bits in `modern`, as in DXC |
| `msad4`, `AddUint64` | `modern`, and `msad4` in `d3d11` | additions and packed bytes |
| `bool` in a buffer | all | a `u32`. A read tests for 0; a write stores 1, as DXC does. FXC stores 0xffffffff |

### Expressions and functions

| HLSL | Dialect | WGSL |
| --- | --- | --- |
| `&&`, `\|\|`, `?:` | `d3d9`, `d3d11` | `&`, `\|` and `select`: all operands run |
| `&&`, `\|\|`, `?:` | `modern` | an `if` when an operand has a side effect, else as above |
| `x + (x = 5)`, `g * f()` | all | `let` before the side effect, so the operands run from left to right |
| `a[i++] = i` | all | a `let` for the part that runs first: the index in `d3d9` and `d3d11`, the value in `modern`, as in FXC and DXC |
| `x[i]` with side effects, such as `a[f()][g()]` | all | a `let` for the part that runs first, as in FXC and DXC. In `d3d9` and `d3d11` this is `i`, but `x` when it is a texture. In `modern` it is `i` when `x` is an array, and `x` when it is a vector, a matrix, a resource or a level in `mips`, also a computed one as in `(v * f())[g()]` |
| Assignments, `++`, `--` and the comma in an expression | all | statements before the expression |
| `out` and `inout` | all | pointers to a copy. The copies go back after the call, in the order of the parameters |
| Overloads, default arguments, methods, namespaces | all that have them | functions with other names, and the arguments written out |
| A `case` that falls into the next one | `modern` | a copy of the code of the next `case`. FXC rejects this; wgslift accepts it in all dialects |
| A `static` variable with a value that WGSL cannot compute in a constant | all | a private variable that `main` sets first. A value with a side effect comes from a function of its own |
| A `static` local with a value that can change while the shader runs | `d3d9`, `d3d11` | `main` sets it first, in the order of the source, as in FXC |
| A `static` local with a value that can change while the shader runs | `modern` | set where the code first comes to it, as in DXC |
| An array in a function that nothing changes, with only numbers in it, and with more than 4 elements or with matrices, arrays or structs as elements | all | a `const` of the module, because FXC fills an array in a function again in each call. It stays in the function when an unrolled loop gives it other values in each pass |
| A constant table with more than 2,047 elements or more than 32 KiB, read only with an index | all | several `const` tables, and a function that reads the right one. WGSL promises at most 2,047 elements in one list of values, and Tint reads a constant with a computed index only up to 32 KiB |
| A uniform that the shader writes | `d3d9` | a private copy that starts with the value of the host |
| Bit fields | `modern` | bits of an integer that the fields share, in the order of DXC. A conversion of such a struct is an error, except `(S)0` and a list with a number for each field |
| Swizzles as targets, `m._m00_m11 = v` | all | one assignment for each component |
| Functions with resources as parameters | all | a copy of the function for each set of resources |
| Resources in local variables, arrays and structs, in parameters that get another value, and in the results of functions | `d3d11`, `modern` | the name of the global resource at each use. The struct keeps its other fields, and a function gets a copy for each set of resources |
| Matrices with one row or one column, and matrices of ints and bools | all | an array of rows |

### Buffers

| HLSL | Dialect | WGSL |
| --- | --- | --- |
| `cbuffer`, `ConstantBuffer<T>` and `$Globals` | `d3d11`, `modern` | a uniform buffer each. Every member lies at its Direct3D offset: members that share 16 bytes become one vector, and `bitcast` reads them |
| `ConstantBuffer<T>` or `TextureBuffer<T>` as a parameter or a local variable | `modern` | a copy of the values |
| All uniforms | `d3d9` | one uniform buffer with the offsets of WGSL. The reflection has each offset, and the `c` register of a source that names one |
| `min16float` and the other minimum types in a constant buffer | `d3d11`, `modern` | 4 bytes for each component, as in FXC and in the reflection of DXC. A change between them and 32-bit types starts at the next 16 bytes. In FXC this also counts for arrays and structs, in DXC only for members outside of them. On Direct3D 12 the code of DXC read 16 bits for each component, against its own reflection: see [this case](../conformance/cases/modern/minimum_types_in_buffer.hlsl) |
| A matrix in a buffer | `d3d11`, `modern` | columns, unless the source says `row_major`. FXC and DXC put some matrices with one row or column, and matrices of `bool`, at different offsets: see [the list](layouts.md#where-fxc-and-dxc-differ). wgslift follows the compiler of the dialect |
| A matrix in a buffer | `d3d9` | rows, unless the source says `column_major`. This is not the default of FXC |
| `StructuredBuffer<float3>` | `d3d11`, `modern` | `array<array<f32, 3>>`, because a `vec3f` takes 16 bytes |
| `ByteAddressBuffer` | `d3d11`, `modern` | `array<u32>` with the address divided by 4 |
| `Buffer<T>`, `RWBuffer<T>` | `d3d11`, `modern` | a storage buffer with 32 bits for each component: `Buffer<unorm float4>` is an `array<vec4f>`. WebGPU has no texel buffers, so the host converts data of another format, such as RGBA8. A warning says so |
| `tbuffer`, `TextureBuffer<T>` | `d3d11`, `modern` | a uniform buffer, as for a `cbuffer` |
| `Append`, `Consume`, `IncrementCounter`, `DecrementCounter` | `d3d11`, `modern` | an atomic in a second storage buffer (`BindingKind::Counter`), which the host creates and resets. `c ? b.IncrementCounter() : 0` counts always in `d3d11`, and in `modern` only when `c` is true |
| A read past the end gives 0, a write there does nothing | `d3d11`, `modern` | a test of `arrayLength`, `textureDimensions` and `textureNumLevels`. See [`bounds_checks`](#options-that-change-results) |
| `InterlockedCompareExchange` | `d3d11`, `modern` | a loop around `atomicCompareExchangeWeak`, which can fail for no reason |
| `InterlockedExchange` on a float | `modern` | `atomicExchange` of the bits |
| `InterlockedMin` and `InterlockedMax` on an `RWByteAddressBuffer` | `d3d11`, `modern` | `atomicMin` and `atomicMax` on a `u32`. An int is not supported, because WGSL has no signed atomic on that buffer. A plain number such as `1` is an int in `d3d11`, as in FXC. In `modern` it is a uint, as in DXC, but `-1`, `1.5` and `true` are ints |

### Textures

| HLSL | Dialect | WGSL |
| --- | --- | --- |
| The layer of an array texture, a float | `d3d11`, `modern` | `i32(round(layer))` |
| A texture that a comparison sampler reads | `d3d11`, `modern` | `texture_depth_2d` and the other depth textures; `Sample` gives a scalar |
| `GatherRed` with four offsets | `d3d11`, `modern` | four gathers |
| `Texture1DArray` | `d3d11`, `modern` | a 2D array texture of height 1 |
| An array of textures | `d3d11`, `modern` | one binding for each element. A computed index becomes a `switch` |
| `textures[NonUniformResourceIndex(i)].Sample(s, uv)` | `modern` | `textureSampleGrad` with the derivatives from before the `switch`, so the mip level is right where `i` changes inside a 2x2 quad. This works in the function that has the `NonUniformResourceIndex`, also for an array of samplers and a texture in a struct. `SampleCmp` gives a warning, because WGSL has no form of it with gradients. `Sample` is an error when the shader also compares a texture of that array |
| A sample offset that is constant after the loop is unrolled | `d3d11`, `modern` | the unrolled loop |
| `tex2Dproj` | `d3d9`, `d3d11` | a division by `w` before the sample |
| `ddx`, `ddy`, `fwidth` | all | `dpdxCoarse`, `dpdyCoarse`, `fwidthCoarse`: one derivative for each 2x2 quad |

### Inputs and outputs

| HLSL | Dialect | WGSL |
| --- | --- | --- |
| `SV_Position` in a pixel shader | all | `1.0 / position.w` as `w`. WebGPU has the inverse |
| `VPOS` | `d3d9` | `position.xy - 0.5`: Direct3D 9 counts pixels, WebGPU gives their centers |
| `VFACE` | `d3d9` | `1.0` or `-1.0` from `front_facing` |
| A pixel output with fewer than 4 components | all | 4 components. The missing ones are 0, 0 and 1; Direct3D leaves them undefined |
| Arrays and structs as inputs and outputs | all | one `@location` for each vector |
| Matrices as inputs and outputs | all | one `@location` for each column in `d3d11` and `modern`, as FXC and DXC do. In `d3d9` one for each row, but FXC takes the columns there too |
| `linear`, `centroid`, `sample`, `noperspective`, `nointerpolation` | `d3d11`, `modern` | `@interpolate` |

The attributes of a vertex shader take the locations 0, 1, 2 and so on, in the order of
the declarations. The values between a vertex and a pixel shader depend on the dialect:

- `d3d11` and `modern`: 0, 1, 2 and so on too, whatever the names are. Two shaders that are
  translated on their own fit together when the pixel shader declares the values in the order
  of the vertex shader. It can leave out the last ones. Direct3D 11 and 12 need the same order,
  but they pack small values into one register, so there a pixel shader can sometimes leave out a
  value in the middle too. Here that needs `Options::locations`.
- `d3d9`: the names connect the stages. `TEXCOORDn` has location n, `COLORn` has n + 8, and
  every other semantic takes the first free location. So does `COLOR0` in a shader that also
  has `TEXCOORD8`, with a warning.

When the two stages differ in another way, set `Options::locations` in both. In a vertex
shader an entry sets the attribute and the output with that semantic. Give both stages the same
list: a value without an entry takes no number of the list.

WebGPU promises the locations 0 to 15. For a higher one, such as `TEXCOORD16` in `d3d9`,
`Reflection::limits` asks for more `maxInterStageShaderVariables`. Where the adapter does not
have that, set a lower number in `Options::locations`.

### Compute

| HLSL | WGSL |
| --- | --- |
| `GroupMemoryBarrierWithGroupSync` | `workgroupBarrier()` |
| `DeviceMemoryBarrierWithGroupSync` | `storageBarrier()`, and `textureBarrier()` when the shader has an `RWTexture` |
| `AllMemoryBarrierWithGroupSync` | `workgroupBarrier()` and the same |
| `WaveIsFirstLane()` | `subgroupExclusiveAdd(1u) == 0u` |
| `WaveReadLaneAt` | `subgroupShuffle`, because the index of `subgroupBroadcast` must be constant |
| `WaveActiveAllEqual` | a comparison with `subgroupBroadcastFirst`, and `subgroupAll` |

## Approximate

wgslift warns about each of these, except where the table says so.

| What | Dialect | What happens | What you can do |
| --- | --- | --- | --- |
| `double` | `d3d11`, `modern` | 32 bits, so less range and precision | split the value in the source |
| `int64_t`, `uint64_t` | `d3d11`, `modern` | only the lower 32 bits. A shift by a constant of 32 or more is an error | keep both halves in a `uint2`; `AddUint64` adds such numbers |
| `float16_t`, `int16_t`, `uint16_t` | `modern` | 32 bits. `(int16_t)40000` stays 40000 | mask the integers in the source |
| `half`, `min16float` and the other minimum types | all | 32 bits, without a warning: HLSL allows it | |
| `GroupMemoryBarrier` and the others without `WithGroupSync` | `d3d11`, `modern` | they also wait for the other threads. In a branch that only some threads take, WGSL forbids them: Tint and Chrome reject the module, naga does not | use the form `WithGroupSync` where all threads pass |
| An offset of `Gather` that is computed or outside of -8 to 7, and any offset on a 1D texture | `d3d11`, `modern` | the position moves by the offset, which can round to another texel | use `Load` |
| The mip levels of a 1D texture | all | WebGPU allows one level, so bias and gradients have no effect. No warning | use a 2D texture of height 1 |
| `precise` | `d3d11`, `modern` | `@invariant` for the `SV_Position` that a vertex shader writes, as a member of a struct, an `out` parameter or the result: a second pass with the same vertices then gets the same depth. No effect elsewhere, without a warning: WGSL has no such word | |
| Formats of `RWTexture2D<float4>` and the others | `d3d11`, `modern` | a format that holds a texel exactly, such as `rgba32float`. No warning, unless the format needs a feature of WebGPU, as the `r8unorm` of `unorm float` does | name the format of the texture with `[[vk::image_format]]` or `Options::texture_formats` |
| Reads and writes of one `RWTexture` | `d3d11`, `modern` | WebGPU allows them for `RWTexture2D<float>`, `<int>` and `<uint>`. More components need its feature `texture-formats-tier2`. It does not allow them for `rg32float`, `rg32sint` and `rg32uint`, so a texture with two components gets the format with four, such as `rgba32float`. A named `rg32float` is an error | read from one texture and write to another, or name another format |
| Products that can be 0 times infinity | `d3d9` | exact by default, faster with [`input_limit`](#options-that-change-results) | |

Small differences that are left:

- In `d3d9`, comparisons with an infinity or a NaN. Direct3D 9 subtracts the two values, so
  `inf == inf` is false there, and `<`, `>` and `!=` are true for a NaN.
- In `d3d9`, 0 times infinity inside of `lerp`, `cross`, `refract` and `faceforward`. WGSL
  has a function for each, and the product in it is NaN, where Direct3D 9 has 0.
- In `d3d9`, a global with a value and without the word `uniform`, such as `float a = 1.5;`, is
  a constant, with a warning. FXC makes it a uniform with a default value.
- `a % b` on floats in `d3d9` and `d3d11`. FXC divides first and WGSL does not, so the last
  bits differ: by 2e-6 at most for numbers up to 16. `fmod` does not have this difference.
- In `modern`, a matrix in a constant buffer that does not start at a multiple of 16 bytes, such
  as `m` in `float a; float3x1 m;`. The reflection of DXC puts it at 4, but the code of DXC reads
  it from 0. wgslift puts it at 4 and reads it there. So a host that writes `m` at 4 gets the right
  values in WebGPU, and wrong ones on Direct3D 12.
- `smoothstep(y, 0, x)` with a `y` that is exactly 0 at run time, and `smoothstep` with
  minus infinity as both edges.
- `isinf` is true in `ps_3_0` also above 2^126, where `rcp` gives 0. In wgslift it is true
  for an infinity only. For the same reason, `a / b` with an infinite `a` and such a `b`,
  and `frexp` of an infinity, are 0 in Direct3D 9 and NaN in wgslift.
- In `modern`, plain numbers that give more than 32 bits, such as `5000000000 * 2`, are not
  supported. DXC converts the 64-bit result.
- In `modern`, `cond ? 3000000000 : -1` converts both numbers to a uint, so the second one
  is 4294967295. DXC converts each number on its own, so it is -1.
- A constant infinity or NaN in arithmetic can give another result on Vulkan, because WGSL
  compilers may assume that none exists.

## Unsupported

Code without a WGSL form is an error, but only when the entry point needs it. A file that
also holds a geometry shader translates as long as you ask for its pixel shader. Types and
names are checked in the whole file, so a name that nothing declares is an error in unused
code too.
[features.md](features.md) has the list and the messages.

WGSL has no variables for textures, samplers and buffers, so wgslift has to know which global
resource each use names:

- An `if` or a `?:` that chooses between two resources needs a constant condition: numbers,
  `true`, `false`, `static const` globals, and local scalars and vectors with such a value that
  get no second one. An argument is not a constant here, also not in `get(true)`. In the value of
  a global variable, only numbers and `static const` globals are constants. `switch` cannot choose
  between two resources, also not with a constant.
- A local array of resources needs a constant index. This can also be a variable with a constant
  value that gets no second one, such as a `const` local.
- The counter of a loop is not a constant here yet, also not with `[unroll]`. So a
  local variable cannot name another resource in the next pass of a loop.
- FXC and DXC accept all of these when the condition or the index is constant after they unroll
  the loops and inline the functions.
- A global array can have a computed index, also in another block or function than the use:
  `Texture2D get(uint i) { return textures[i & 3]; }`. The index can depend on constants,
  uniforms, read-only buffers, arguments and variables that get no second value. Any other
  index is an error there. Compute it in the block that uses the resource, and write
  `textures[index]` in that block.
- A function that gives a resource and also changes something, such as a buffer or an `out`
  parameter, has to be the whole value of a variable: `Texture2D a = next();`, not `next()[p]`.
- A struct with a resource in it can be a local variable, a parameter or a result. It cannot
  yet be a global variable, a member of a constant buffer, an element of an array or an input
  of the entry point.

An array that lists more than 2,047 elements has to be a constant that the shader reads with an
index. It is an error when the shader changes it, copies it as a whole, or gives it to a function,
and inside of another array.

Chrome also rejects a shader that has a local or `static` variable of more than 32 KiB, that copies
any other value of this size, or that reads such a constant with a computed index. Examples are
`float4 a[2500]` in a function, and an array of 1,000 matrices from a constant buffer as an
argument. wgslift gives a warning for it, except with `Target::Naga`.

Dropped without a message, because the result is the same or Direct3D has them only as
hints: `[unroll]`, `[loop]`, `[flatten]`, `[branch]`, `[fastopt]`, `[RootSignature]`, the
state in `sampler_state` and in effect files, and annotations. Set the filter and the
address modes of a sampler in the host.

Dropped with a warning:

- `[earlydepthstencil]`: a pixel that fails the depth test still writes to an
  `RWStructuredBuffer`.
- `[WaveSize]`: WebGPU chooses the number of lanes.
- `[WaveOpsIncludeHelperLanes]`: the device decides if helper lanes count.
- `[[vk::offset]]`: a member stays at its Direct3D offset.
- `[[vk::push_constant]]`: the block is a uniform buffer.
- `[[vk::constant_id]]`: the variable is no `override` of WGSL. Without `static` it is a uniform,
  with `static` it keeps its value.
- `[[vk::index(1)]]` for blending with two sources: every output has a `@location` and none
  has a `@blend_src`.
- The value of a global variable that is a uniform, and of a `groupshared` variable.

`[[vk::location]]` is dropped without a message. `Options::locations` sets a location.

Direct3D 9 draws a pixel half a pixel away from where Direct3D 10 and WebGPU draw it.
wgslift does not correct this. A port of a Direct3D 9 renderer drops the half-pixel offset
from its vertices, as a port to Direct3D 10 does.

## Undefined in HLSL

Do not depend on these: the two Direct3D compilers, or two GPUs, can already differ.

| What | wgslift |
| --- | --- |
| Float to int conversion of a NaN or of a value out of range. Direct3D 11 and 12 give 0 and the nearest int | `i32(x)`; on wgpu the largest value was 2147483520, and a NaN gave -2147483648 |
| `a / b` and `a % b` on ints with `b == 0` | the WGSL operator, which gives `a` and 0. A constant 0 gives a warning |
| The order of the arguments of a call, also of `InterlockedAdd` and the others. FXC goes from left to right. DXC goes from right to left for DXIL and from left to right for SPIR-V | from left to right. In `modern`, a warning where the order matters |
| An index with a side effect in the target of `+=` and similar, or in an `inout` argument. FXC runs the `i++` in `b[i++] += f(x)` twice when `f` is a function of the shader, and in `f(b[i++])` always. DXC runs it twice for an `inout` element of a local array. FXC also runs the `i++` in an `out` argument `b[i++]` after the other arguments | once, in its place in the row of the arguments |
| A variable without a value, also `groupshared` | WGSL sets it to 0 |
| Derivatives, and samples without a level, in a branch that only some pixels of a quad take | the same freedom. See `uniformity` below |
| `atan2(0, 0)` | `atan2`, which gave 0, pi/2 or NaN on different back ends |
| A computed index past the end of a local array, a vector or a matrix | WGSL uses some element of the same array, or skips the write |

An index past the end of a `cbuffer` gives 0 in Direct3D 11. WGSL reads some element of the
array, and `bounds_checks` has no effect on uniform buffers.

`SV_VertexID` and `SV_InstanceID` do not count the first vertex and the first instance of
a draw call in Direct3D. `vertex_index` and `instance_index` do. The values are the same
when both start at 0.

## Differences between WebGPU implementations

The WGSL specification leaves more open than Direct3D does. These are differences that we
saw between naga 30 on Vulkan, naga 30 on Direct3D 12, and Chrome 159 on Direct3D 12, all
on Windows. Other versions and GPUs can behave differently.

| What | Seen | What wgslift does |
| --- | --- | --- |
| `x != x` for a NaN | false on Vulkan with naga | prints `!(x == x)`, and tests bits in `isnan` |
| `position.w` in a pixel shader | `1 / w`, but `w` in wgpu 30 on Direct3D 12. [wgpu 31.0.0 fixes it](https://github.com/gfx-rs/wgpu/pull/10733) | prints `1.0 / position.w`, so in wgpu 30 on Direct3D 12 the shader gets the inverse |
| Uniformity of samples | Tint and Chrome reject a sample in a non-uniform branch, naga does not check | prints `diagnostic(off, derivative_uniformity);` |
| Uniformity of barriers | Tint and Chrome reject a barrier after a branch on `groupshared` memory, a writable buffer or a thread id. DXC and naga accept it | nothing, and there is no warning. No option changes this: move the barrier out of the branch |
| `SV_ClipDistance` of a vertex shader | wgpu has no `CLIP_DISTANCES` on Direct3D 12 | names the feature `clip-distances` in the reflection |
| `enable subgroups;` | needed by Tint and Chrome, an error in naga | [`Options::target`](#options-that-change-results) |
| `(a + b) - a` | reassociated by naga on Vulkan and Direct3D 12, not by Chrome | nothing; FXC and DXC also reassociate |
| Floats below 2^-126 | kept on Vulkan with naga, 0 on Direct3D 12 as in Direct3D 9 and 11: `ceil(1e-39)` is 1 or 0 | nothing |
| `tanh(100)` | NaN when wgpu uses FXC, else 1 | nothing |
| Pack functions with a value above 65504 | infinity on Vulkan, 65504 on Direct3D 12 | `f32tof16` uses bit operations |
| `m[i] = v` with a computed `i` on a local or `static` `mat2x2f`, `mat2x3f` or `mat2x4f` | writes the other column in Chrome 159 on Direct3D 12 with an NVIDIA GPU. Right with three or four columns, and in the same Chrome with `--disable-dawn-features=use_dxc` | nothing |
| Lanes of a wave in a pixel shader | the size and the layout differ for each GPU, also in Direct3D | nothing |
| Statements inside of each other | Tint stops at 127 levels | nothing |

A shader can need more than the default limits of WebGPU: a compute shader in Direct3D may
have 1024 threads in a group and 32768 bytes of `groupshared` memory, and WebGPU promises
256 and 16384. `Reflection::limits` and `Reflection::features` have what the shader needs;
request that from the adapter.

## Options that change results

| Field of `Options` | Default | Effect |
| --- | --- | --- |
| `bounds_checks` | `true` | Tests each index of a texture and a storage buffer. With `false` the module is shorter, and an index past the end reads or writes another element of the same resource, or does nothing |
| `input_limit` | `None` | A promise about the uniforms, inputs and texels: none is a NaN or larger than the limit. `d3d9` then prints a plain `a * b` where the product of the limits cannot be infinite. A wrong promise brings back NaN where Direct3D 9 has 0. No effect in the other dialects |
| `loop_limit` | `None` | The most loop passes of one invocation, summed over all loops. When they are used up, every loop ends and the shader goes on with the values that it has. Loops that hold a barrier, also in a function that they call, share a second budget of the same size, because WGSL allows a barrier only in uniform control flow. So the total is at most twice the limit |
| `target` | `WebGpu` | `Naga` leaves out `enable subgroups;`. With a `[numthreads(x, y, z)]` where `y` or `z` is above 1, naga has no index of the lane, so the shader counts the lanes that start, with a warning. This is the same when the wave is full |
| `texture_formats` | none | The format of an `RWTexture`. A format with fewer bits rounds, as in Direct3D |
| `locations`, `bindings`, `group` | | Only the numbers of the interface. The values stay the same |

Each field of `Dialect` switches one rule. Start with a constructor and change a field when
the source needs it:

<!-- from: crates/wgslift/tests/guides.rs -->
```rust
let mut dialect = wgslift::Dialect::d3d11();
dialect.short_circuit = true;
```

| Field of `Dialect` | `d3d9` | `d3d11` | `modern` | When it is on |
| --- | --- | --- | --- | --- |
| `abs_domain_math` | on | off | off | `pow`, `sqrt`, `rsqrt` and the logarithms take `abs(x)` |
| `legacy_multiply` | on | off | off | 0 times anything is 0 |
| `legacy_intrinsics` | on | off | off | `round`, `isnan`, `isfinite`, `lit` and `frexp` as in shader model 3 |
| `short_circuit` | off | off | on | `&&`, `\|\|` and `?:` skip the operands that they do not need |
| `writable_globals` | on | off | off | the shader may assign to a uniform. Without it, that is an error |
| `for_init_outer_scope` | on | on | off | the variable of a `for` stays visible after the loop |
| `constant_buffers` | off | on | on | a uniform buffer for each `cbuffer`, with the offsets of Direct3D 10 |
| `column_major` | off | on | on | buffers hold matrices by columns |
| `fxc` | on | on | off | the preprocessor and plain numbers as in FXC |
| `uniformity` | `DirectiveOff` | `DirectiveOff` | `DirectiveOff` | `Keep` leaves out the `diagnostic` line, so Tint and Chrome can reject the module |
