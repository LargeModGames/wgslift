# Changelog

All notable changes to this project are documented in this file. The format is based
on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and this project uses
[Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

### Added

- `wgslift`: the texture and sampler objects of Direct3D 10 and later: `Texture1D` to
  `TextureCubeArray`, `Texture2DMS`, `SamplerState` and `SamplerComparisonState`, with
  `Sample`, `SampleBias`, `SampleLevel`, `SampleGrad`, `SampleCmp`, `Gather`, `Load`,
  `GetDimensions` and `[]`. A texture that is compared becomes a depth texture.
- `wgslift`: `Buffer`, `StructuredBuffer`, `ByteAddressBuffer` and their `RW` forms,
  `AppendStructuredBuffer`, `ConsumeStructuredBuffer` and `RWTexture1D` to `RWTexture3D`,
  with the byte layout of Direct3D. `Options::texture_formats` or `[[vk::image_format]]`
  names the format of an `RWTexture`.
- `wgslift`: compute shaders (`Stage::Compute`): `[numthreads]`, `groupshared`, the
  barriers and the `Interlocked` functions.
- `wgslift`: the wave and quad functions of shader model 6.0 (and `QuadAny`, `QuadAll`)
  as subgroup functions, `SV_PrimitiveID` in a pixel shader and `SV_ClipDistance` in a
  vertex shader. An input without an equivalent is an error only when code reads it.
- `wgslift`: offsets of texture functions that become constant when a loop is unrolled or
  a function is copied, as in fxc and dxc, and any offset of `Load`.
- `wgslift`: the intrinsics `select`, `and`, `or`, `fma`, `dot2add`, `msad4`,
  `AddUint64`, `isnormal`, the bit casts and bit counts, `f16tof32`, `f32tof16`, the
  packed byte functions, and the coarse and fine derivatives. All intrinsics take the
  scalars and matrices that they take in HLSL.
- `wgslift`: `Options::target` chooses between WGSL for the browsers and for naga, which
  rejects `enable subgroups;`.
- `wgslift`: a file can also hold geometry and tessellation shaders.
- `wgslift`: `Reflection::features` and `Reflection::limits`: what the WebGPU device needs
  besides the defaults.
- `wgslift`: resources as function parameters and local variables, and arrays of resources
  with constant or computed indexes. The functions are copied for each set of resources.
- `wgslift`: `Options::bindings` chooses the `@group` and the `@binding` of the resources:
  packed as before, from `register`, `space` and `[[vk::binding]]`, or from a function.
  `Binding::array_index` tells the elements of an array of resources apart.
- `wgslift-cli`: `--bindings` and `--shift`.
- `wgslift`: `Options::input_limit`, a promise about the values of the host that leaves
  out most tests for zero times infinity in the Direct3D 9 dialect. MilkDrop shaders took
  14 % less time on an integrated AMD GPU and 2 % less on an RTX 4070 Ti SUPER.
- `wgslift-cli`: `--input-limit`.
- `wgslift`: HLSL that wgslift cannot translate is an error only when the entry point
  needs it. Files with functions, types and variables for other stages or for features
  that WebGPU does not have translate now, and so do effect files with state objects.
- `wgslift`: templates of HLSL 2021: functions, methods, structs and aliases, with
  specializations, values as parameters, default arguments and the deduction of dxc.
- `wgslift`: `NonUniformResourceIndex`.
- `wgslift`: `return f();` in a `void` function when `f` is `void` too, as in DXC.
- `wgslift`: a local can name an element of a resource array, `Texture2D t = maps[i];`.
- `wgslift`: `float4(a, b) = value`, and `Matrix`, `Vector`, `Float` and the other names of
  the effect files in any case, as in fxc.
- `wgslift`: an enum with a value above 2147483647, such as `0xFFFFFFFF`, is a `uint` as in
  dxc. Next to an `int` or a plain number, every enum is an `int`.
- `wgslift`: overloads can differ only in `half`, `double`, `min16float` and the other
  types that are 32-bit in WGSL, and a call takes the one that dxc takes.
- `demos`: a renderer and four compute shaders in HLSL that are translated at run time and
  drawn with wgpu, and `demos/src/bridge.rs`, which turns a `Reflection` into wgpu
  layouts, bindings and uniforms.
- Playground: a preview that draws or runs the shader with the WebGPU of the browser,
  tables of the reflection, examples, and links to a shader.
- `wgslift`: Direct3D 9 samplers as function parameters, local variables and arrays.
- `wgslift`: a struct or an array converts to another one with the same scalars, as in fxc.
- `wgslift`: `Options::bounds_checks`, on by default: a read outside of a texture or a
  buffer gives 0 and a write there does nothing, as in Direct3D.
- `wgslift`: `cbuffer` and `ConstantBuffer` as uniform buffers of their own with the
  layout of Direct3D 10, `packoffset`, and any type as a uniform.
- `wgslift`: matrices, arrays and nested structs as inputs and outputs, `linear`,
  `centroid`, `sample`, `noperspective` and `nointerpolation`, `SV_SampleIndex`,
  `SV_Coverage`, `SV_DepthGreaterEqual`, and `uniform` and resource parameters of the
  entry point. `Options::locations` sets the `@location` of a semantic.
- `wgslift-cli`: `--stage compute`, `--dialect d3d11`, `--location`, `--format`,
  `--target` and `--no-bounds-checks`. `--validate` accepts the optional features.
- `wgslift`: matrices of any component type with 1 to 4 rows and columns, such as
  `int2x2`, `bool3x3` and `float1x4`. The ones that WGSL has no type for print as an
  array of rows.
- `wgslift`: comparisons, `!` and `?:` on matrices, writes to several matrix elements
  at once (`m._m00_m11 = v`), and conversions between a matrix and a vector of the
  same size.

- `wgslift`: `Dialect::d3d11()` for shader models 4 and 5 as FXC reads them, and the
  switches `short_circuit` and `legacy_intrinsics`.
- `wgslift`: casts between structs, arrays and vectors with the same number of
  components, and from a scalar to a struct with a copy in each member.

- `wgslift`: arrays that take their size from their value (`float a[] = { 1, 2, 3 }`),
  and `case`s that fall into the next one, which copy its code.
- `wgslift`: any constant expression as an array size, a `case` label or a template
  argument: `const` locals, function-style casts and intrinsics.

### Changed

- `wgslift`: `Reflection` has one list, `bindings`, for the uniform buffers, storage
  buffers, textures and samplers. Each `Binding` has its HLSL name, group, binding,
  `register` and `kind`. It replaces `uniform_buffer`, `textures` and `group`. A
  `Member` has its `LayoutType` with the strides and the order of a matrix.
- `wgslift`: in `Dialect::d3d11()` and `Dialect::modern()` a matrix in a buffer is
  column-major, as in fxc and dxc. The Direct3D 9 dialect keeps the rows, unless the
  source says `column_major`.
- `wgslift`: `TEXCOORDn` takes location n and `COLORn` location n + 8 in every stage, so
  a vertex and a pixel shader that are translated on their own fit together. Other
  semantics take the first free locations.
- `wgslift`: a pixel shader output always has 4 components, as WebGPU needs for an RGBA
  target. The ones that the shader does not write are 0, 0 and 1.
- `wgslift`: `SV_Position.w` in a pixel shader is the w of the vertex shader. WebGPU
  gives 1 / w.
- `wgslift`: `a / b` and `a % b` of uints give 0xffffffff when b is 0, as in Direct3D. WGSL
  gives a and 0. The result for ints is undefined in HLSL: fxc and dxc differ.
- `wgslift`: in `Dialect::modern()` a call takes the intrinsic and not a function with the
  same name when the intrinsic takes the arguments, as in dxc. There is a warning.
- `wgslift`: a name whose declaration has an error is not reported again where it is
  used, and at most 100 errors are reported.
- `wgslift`: nothing after a part that wgslift cannot translate is reported in the same
  function, because it often follows from it.
- `wgslift`: plain integers follow the compiler of the dialect. In FXC they have 32 bits,
  and `0x10` and `010` are `uint`. In DXC they have 64 bits and take the type of the other
  operand, so `(float)(1 << 31)` is positive. A result that needs more than 32 bits is an
  error. `float3(1, -2, 3)` no longer prints `f32(-2i)`.
- `wgslift`: more invalid HLSL is an error, as in fxc and dxc: two declarations of a
  name in one scope, writes to `const` variables, vector conditions, `float4(x)` with
  too few values, arithmetic assignments to a bool, `?:` on structs and arrays, casts
  between matrices of different shapes, and loops that never end.
- `wgslift`: in `Dialect::d3d11()` a `for` variable stays visible after the loop.
- `wgslift`: `Dialect::modern()` is HLSL 2021: `&&`, `||` and `?:` evaluate only the
  operands that they need. Use `Dialect::d3d11()` for the rules before 2021.
- `wgslift`: a constant infinity or NaN keeps its value in the dialects other than
  Direct3D 9. It used to become the largest number or 0.
- `wgslift`: an integer division by a constant 0 and a constant index out of bounds
  are errors.
- `wgslift`: `ddx`, `ddy` and `fwidth` use the `Coarse` functions of WGSL, because
  Direct3D takes one derivative for each 2x2 quad.
- `wgslift`: a global that the shader writes and reads first starts with the value that
  the host set, as in Direct3D 9, so it is a member of the uniform buffer. One that a
  function of the shader overwrites first is not.
- `wgslift`: `SamplerDim` is no longer public, because `BindingKind::Texture` has a
  `TextureDimension`.

### Fixed

- `wgslift`: the value of a `static` in a `cbuffer` can read the members of that buffer.
- `wgslift`: a value that a function call in a later operand changes is read first,
  and the operands of `?:` run in order: `g * f()` and `f(1) ? f(2) : f(3)`.
- `wgslift`: constants that WGSL rejects are folded with the rules of HLSL: `1 << 33`,
  `2147483647 + 1`, `-1u`, `1.0 / N` and `smoothstep(0.5, 0.5, x)`.
- `wgslift`: expressions of plain float numbers are computed in double precision.
- `wgslift`: `a & 1` on an `int`, and arguments such as `f(a < b, c > d)`, print valid
  WGSL.
- `wgslift`: `pow` with a constant exponent of -4 to 6, or 8, keeps the sign of the
  base as fxc does. `mad` keeps ints, `sign` of a `uint` is 0 or 1, and `frexp` takes
  the exponent from the bits. In the Direct3D 9 dialect `round` rounds halves up.
- `wgslift`: `isnan`, `isinf` and `isfinite` test the bits, so they are right on Vulkan.
  In the Direct3D 9 dialect `isnan` is false and `isfinite` is true, as in fxc.
- `wgslift`: `fmod` rounds as in Direct3D. `pow(0, 0)` is 1 in the Direct3D 9 dialect,
  and `pow` of two constants keeps the sign of a negative base.
- `wgslift`: `smoothstep` with equal edges is a step, also on Vulkan, and `clamp` of
  constants with `low` above `high` gives the value of fxc and dxc.
- `wgslift`: intrinsics with only bool arguments compute with floats, and globals can use
  intrinsics that naga cannot evaluate in a constant.
- `wgslift`: calls in the value of a global run in order. Two calls, a default argument
  and `pow` with a void argument no longer panic.
- `wgslift`: `ddx`, `clip`, `discard` and samples without a level are errors only in
  functions that the entry point calls, and also in a compute shader.
- `wgslift`: a vertex shader that writes `POSITION` and no `SV_Position` is an error
  outside the Direct3D 9 dialect. It got a clip position that Direct3D does not give it.
- `wgslift`: a function with the name of an intrinsic no longer hides the intrinsic for
  other arguments, such as a `mul` of two quaternions next to `mul(vector, matrix)`.
- `wgslift`: `!=` and conditions on floats are true for a NaN in the Direct3D 11 and
  modern dialects.
- `wgslift`: the choice between overloads follows fxc. It picked another function for
  some calls (`f(int)` instead of `f(float2)` for a float) and called others ambiguous.
- `wgslift`: calls of overloads and chains of constants no longer take exponential time.
- `wgslift`: a `static` variable in a `cbuffer` is not a uniform.
- `wgslift`: code after a `return` is left out, which Tint could reject.
- `wgslift`: `float1x3` and `float3x1` are matrices, not vectors, so `m[0]` is a row,
  and `mul(float3x1, float1x3)` is the outer product.

- `wgslift`: the largest `float` prints as `3.4028234e38f`. Tint rejected the earlier
  `3.4028235e38f`, so shaders with a `legacy_multiply` product of large values failed
  in Chrome.
- `wgslift`: a value that a later operand changes is read first, as fxc does:
  `x + (x = 5)`, `f(a, a = 5)`, `a[i] = i++` and `float2(a, a = 5)` used the changed
  value. The indexes of `a[i][j]` are evaluated from right to left.

## [0.2.0] - 2026-12-01

### Added

- `wgslift`: enums and `enum class`, global or local, with `int` or `uint` values, in
  expressions, `case` labels and array sizes.
- `wgslift`: namespaces, nested and unnamed included. A name inside a namespace
  finds its own namespace first, and the WGSL name of `N::x` is `N_x`.
- `wgslift`: struct bases, methods (called as `obj.m()`, with fields as plain names
  or `this.x`), static fields and methods, nested types (`O::I`), and structs,
  typedefs and enums defined inside a function. A derived object can call the
  methods of its bases. A chain of more than 16 bases is an error.
- `wgslift-syntax`: `Diagnostic::render` shows the source line with carets under the
  span and the `#include` chain of its file. `Diagnostic` now implements `Display`
  and `std::error::Error`, and `SourceFile` has `included_from` and `line_text`.
- `wgslift-syntax`: character literals such as `'a'` are one token and have their
  character code in `#if` (`TokenKind::Char`).
- `wgslift-syntax`: variadic macros with `__VA_ARGS__`, the built-in macros
  `__LINE__`, `__FILE__` and `__has_include`, the directives `#elifdef`, `#elifndef`
  and `#warning`, and `#line`, which renumbers the lines and the file name in later
  diagnostics.
- `wgslift-syntax`: `unsigned int`, `signed int`, `enum`, `enum class`, `namespace`
  with qualified names such as `N::f`, struct bases, member functions and nested
  types, local structs, typedefs and enums, `[[vk::...]]` attributes, attributes on
  more declarations, `register(c1[2])`, `RWTexture2D<unorm float4>`, and the modifiers
  `globallycoherent`, `reordercoherent`, `export`, `payload`, `vertices`, `indices`
  and `primitives` parse. A qualified name keeps its `::` in the AST.
- `wgslift-syntax`: a hex float or a binary number gives one "is not a valid
  number" error. HLSL has neither form.
- `wgslift`: Direct3D 9 vertex shaders with `Stage::Vertex`. Inputs become vertex
  attributes in order, `POSITION` becomes the clip position, and `TEXCOORDn` and
  `COLORn` outputs take the locations that a pixel shader reads them from. Pixel
  shader operations, such as `discard`, `ddx` and `tex2D`, are errors there; use
  `tex2Dlod`. A `PSIZE` output is dropped with a warning.
- A browser playground in `playground/`: wgslift compiled to WebAssembly, with naga
  validation, published to GitHub Pages by the `Playground` workflow.
- `wgslift-cli`: the `wgslift` command translates an HLSL file to WGSL. It shows
  each error with its source line, checks the WGSL with naga (`--validate`) and
  writes the reflection as JSON (`--reflect`).
  `--stage vertex` translates a vertex shader.
- `wgslift-syntax`: `parse_into` parses into an existing `SourceFiles`, so the
  spans of several parses share one file table.
- `wgslift-syntax`: the tokens `::`, `->` and `...` (`Punct::ColonColon`,
  `Punct::Arrow`, `Punct::Ellipsis`).
- `wgslift`: `Options::group` puts the uniform buffer, the textures and the samplers
  in another bind group, and `Reflection::group` reports it. The default is 0.
- `wgslift`: the optional `serde` feature derives `Serialize` and `Deserialize` for
  `Reflection` and its parts.
- `wgslift`: `TextureBinding::register` and `UniformMember::register` report the slot
  of a `register(...)`, such as `s2` or `c4`, for a host that maps Direct3D 9 slots.
  The binding numbers stay wgslift's own.
- `wgslift`: a uniform matrix with `column_major` is stored column by column, as fxc
  packs it, and read through `transpose()`. A matrix without the keyword stays
  row-major.
- `wgslift`: `Dialect::modern()`, standard HLSL arithmetic and scoping without the
  Direct3D 9 behaviours.
- `wgslift`: the intrinsics `refract`, `faceforward`, `ldexp`, `frexp`, `isfinite`,
  `dst`, `D3DCOLORtoUBYTE4`, `rcp` and `mad`, and the texture functions `tex1Dlod`,
  `tex1Dbias`, `tex1Dgrad`, `tex1Dproj`, `tex3Dgrad`, `tex3Dproj`, `texCUBEgrad`,
  `texCUBEproj` and the 4-argument `tex1D`, `tex3D` and `texCUBE`. `noise` is a clear
  error, because it exists only in texture shaders.

### Changed

- `wgslift-syntax`: columns count characters, not bytes, so a column after
  non-ASCII text is right.
- **Breaking:** the public enums of `wgslift-syntax` and `wgslift::SamplerDim` are
  `#[non_exhaustive]`, so new HLSL syntax can add variants without a break. A
  `match` on them outside the crate needs a `_` arm.
- `wgslift`: a local that the shader never writes prints as `let`, not `var`.
- `wgslift`: uniforms take their WGSL names only among the uniform fields, so a
  local or function with the name of a uniform, such as `time`, keeps its name.
- `wgslift`: a struct that the translated shader does not use is not printed.
- `wgslift`: a private global that nothing reads is not printed, and neither are
  the stores to it.
- `wgslift`: a whole read of a uniform array with more than 8 padded elements goes
  through one small helper function, not one constructor with every element.

### Fixed

- `wgslift`: a shift has the type of its left side, so `int >> uint` is an
  arithmetic shift that keeps the sign, as in HLSL.
- `wgslift`: an unsigned literal that is converted to `int` keeps its bits:
  `int m = 0xFFFFFFFF;` is -1, not 2147483647.
- `wgslift`: `?:` on a matrix, a struct or an array prints valid WGSL. It used
  `select`, which WGSL permits only on scalars and vectors.
- `wgslift`: a `const` global can size an array in a struct, a typedef or a
  function parameter, and its value can use arithmetic and a sign:
  `static const int K = -1;` is a valid `case` label.
- `wgslift`: a `case` that ends in a block with a `break`, as in
  `case 0: { r = 1; break; }`, no longer gives a false fallthrough error.
- `wgslift`: a global or `static` local whose value calls a function keeps that
  call, also when nothing reads the variable. The call was dropped with its effects.
- `wgslift`: a 1D texture sample with a level prints `textureSample`, because WGSL
  has no `textureSampleLevel` for `texture_1d`.
- `wgslift`: a write to a local or a parameter no longer counts as a write to
  a global with the same name. In `Dialect::d3d9_legacy` such a global lost its
  uniform and read as 0, and a `static const` global gave a false error.
- `wgslift-syntax`: a UTF-8 byte order mark at the start of a file is skipped.
  It broke a directive or a declaration on the first line.
- `wgslift`: `vector<int>` without a size is `int4`, not `float4`, and `matrix<int>` is
  an error, because only `float` matrices are supported.
- `wgslift`: a constant vector with an infinite or NaN component, such as
  `log(float2(0, 1))` or `normalize(float2(0, 0))`, folds to finite literals. WGSL
  rejected the shader when it created it.
- `wgslift`: an array of samplers, as a global or a parameter, is a clear error.
  It made an invalid uniform or a confusing error.
- `wgslift`: an input or output of the entry point without a semantic, a matrix
  or array output, and a vector `VFACE` input are errors, as in fxc. The output
  was dropped and the input read as 0 without a message.
- `wgslift`: a `case` label that appears twice, a second `default`, and a label
  outside the 32-bit range are errors. They printed WGSL that did not validate.
- `wgslift`: overload resolution checks that an `out` or `inout` argument is a
  variable, and converts an `out` value from the parameter to the argument. It
  chose an overload that failed later, or called a valid call ambiguous.
- `wgslift`: a function that calls itself, directly or through other functions,
  is an error, as in fxc. It printed WGSL that did not validate.
- `wgslift`: the default value of a parameter uses the names at its declaration.
  A local of the caller with the same name replaced a global in it.
- `wgslift`: the values that the entry point sets in globals and `static` locals
  come in dependency order. A global whose value called a function read that
  function's `static` local before it was set.
- `wgslift`: a `groupshared` global is a clear error until compute shaders are
  supported. It became a uniform.
- `wgslift`: a constant integer, for an array size or a `case` label, can use
  `~`, `!`, `&`, `|`, `^`, `&&`, `||`, comparisons, `?:`, `true`, `false` and casts
  to `int`, `uint` and `bool`.
- `wgslift`: the sized type names `int32_t`, `uint32_t`, `float32_t`, `float16_t`,
  `int16_t`, `uint16_t`, `min12int`, `int64_t`, `uint64_t` and `float64_t` map to
  WGSL types. The parser accepted them, but they were unknown types. The 64-bit
  ones are 32-bit in WGSL and give a warning, as `double` does.
- `wgslift`: an `SV_` semantic that wgslift does not support yet, such as
  `SV_SampleIndex` or `SV_Coverage`, is a clear error. It became a plain location.
- `wgslift-syntax`: a backslash-newline joins lines everywhere, also inside a
  name, a number, an operator or a string. `#define F\` + newline + `(x)` stays a
  function-like macro. Spans still point at the source as written.
- `wgslift-syntax`: `#pragma once` works, `#include MACRO` is macro-expanded, and a
  `<...>` file name keeps its spaces and any `//` inside it.
- `wgslift-syntax`: `#if` accepts the comma operator inside parentheses.
- `wgslift-syntax`: a macro redefined with a different body or parameter list gives
  a warning. A `#` in a function-like macro that is not followed by a parameter is
  an error, and so is a `#x` string that ends in a stray `\`.
- `wgslift-syntax`: a line break in an `Options::defines` name or value becomes a
  space, so it can no longer add directives.
- `wgslift-syntax`: a macro that expands to nothing keeps its leading space, and a
  token made by `##` hides only the macros that both halves hide.
- `wgslift-syntax`: `(vector<float, 2>(1, 2)).y` parses as a constructor, and a
  variable with the name of a type hides that type in its scope, so
  `(texture) + 1` is an addition.
- `wgslift-syntax`: a `>` inside an annotation value no longer closes the
  annotation, and a technique with annotations gives one error, not a list.
- `wgslift-syntax`: a second semantic or `packoffset` on one declarator, a
  character that is not valid HLSL, and numbers such as `1.5u` or `1e+x` are
  errors. Adjacent string literals join into one string.
- `wgslift-syntax`: `template`, `class` and `interface` give "is not supported yet",
  not a chain of syntax errors.
- `wgslift`: an error inside a `predeclare` item names the item's own file and
  line. It named the main file at a wrong line.

## [0.1.1] - 2026-11-28

`wgslift-syntax` has no changes in this release. It keeps the version of the workspace.

### Fixed

- `wgslift`: `Dialect::d3d9_legacy` multiplies as Direct3D 9 hardware does: 0 times
  anything, infinity and NaN included, is 0 in products, quotients, `dot`, `mul`
  and `normalize` (the new `Dialect::legacy_multiply`). A shader that divides 0 by
  0, for example with a MilkDrop `q` variable that is never set, no longer turns
  black.

## [0.1.0] - 2026-11-27

### Added

- `wgslift-syntax`: an HLSL front end with source spans on every node.
  - A preprocessor: object-like and function-like macros with `#` and `##`,
    `#if`/`#ifdef`/`#ifndef`/`#elif`/`#else`/`#endif`, `#undef`, `#error`, and
    `#include` through an `IncludeResolver`. `#line` and `#pragma` are ignored.
  - `#if` follows C: `&&`, `||` and `?:` short-circuit, and a `u` suffix makes
    unsigned arithmetic.
  - A parser for functions, global and local declarations, structs, typedefs,
    `cbuffer`/`tbuffer` blocks, semantics, `register` (with a profile or a register
    space, one for each profile) and `packoffset`, annotations, `sampler_state` and
    D3D10 `SamplerState s { ... }` blocks, geometry, hull and domain shader
    parameters, attributes, all statements and all expressions.
  - Error recovery: after an error the parser goes on at the next statement, item,
    member, sampler state or `case`.
  - Limits for hostile input: nesting (`MAX_DEPTH`), expression tree depth
    (`MAX_TREE_DEPTH`), macro expansion work (`MAX_EXPANSION_WORK`), `#if` nesting,
    include depth (`MAX_INCLUDE_DEPTH`) and included files (`MAX_INCLUDES`).
- The `milkdrop_corpus` example parses every shader in a folder of MilkDrop presets.
- `wgslift`: a translator from Direct3D 9 pixel shaders (shader models 2 and 3) to
  WGSL.
  - `translate` with `Options`: the entry point, macros, a prelude, predeclared
    names, an `IncludeResolver`, and the `Dialect` of older compilers
    (`Dialect::d3d9_legacy`, the default: the absolute value in `pow`, `log` and
    `sqrt`, writable uniforms, `for` variables visible after the loop, and the
    `Uniformity` policy for derivatives in non-uniform control flow).
  - Type checking with the HLSL conversion rules, overload resolution, the HLSL
    intrinsics, `out` and `inout` arguments (swizzles included), static locals set
    once when the shader starts, and constant folding of values that leave the
    finite range.
  - `Output` with the WGSL text and a `Reflection`: the WGSL entry-point name, the
    uniform buffer layout (offsets, array strides and struct fields), the texture
    and sampler bindings, and the entry inputs and outputs. `Failed` holds the
    diagnostics with their source spans.
  - `Options::loop_limit`: a budget of loop passes per invocation, summed over all
    loops, for untrusted shaders.
  - Limits for hostile input: array and struct sizes, constant integer overflow,
    and deep expressions, which are split into `let` and `const` temporaries.
- The `milkdrop_translate` example translates every shader in a folder of MilkDrop
  presets and checks the WGSL with naga and, with `--tint`, with Tint.

[Unreleased]: https://github.com/LargeModGames/wgslift/compare/v0.2.0...HEAD
[0.2.0]: https://github.com/LargeModGames/wgslift/compare/v0.1.1...v0.2.0
[0.1.1]: https://github.com/LargeModGames/wgslift/compare/v0.1.0...v0.1.1
[0.1.0]: https://github.com/LargeModGames/wgslift/releases/tag/v0.1.0
