# Changelog

All notable changes to this project are documented in this file. The format is based
on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and this project uses
[Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

## [0.3.0] - 2026-12-23

wgslift now compiles HLSL for Direct3D 11 and 12 as well as Direct3D 9: pixel, vertex and
compute shaders, resource objects, constant buffers with the layout of Direct3D, HLSL 2021 and
a reflection that is enough to make the bind group layouts. The results are compared with
Direct3D on a GPU. [Migrating from 0.2](docs/migrating-from-0.2.md) goes through the breaking
changes.

### Breaking changes

- The default dialect is `Dialect::modern()`, HLSL 2021 as dxc reads it, in the library and in
  the command. Direct3D 9 shaders need `Dialect::d3d9_legacy()` or `--dialect d3d9`.
- `Reflection` has one list, `bindings`, for uniform buffers, storage buffers, textures and
  samplers. It replaces `uniform_buffer`, `textures` and `group`. A `Member` has its
  `LayoutType` with the strides and the order of a matrix. `SamplerDim` became
  `TextureDimension`.
- The JSON of the reflection uses the words of WebGPU: `"type": "uniform-buffer"`, `"2d-array"`,
  `"unfilterable-float"`, `arrayIndex`. `--reflect` adds a `version` and the `stage`.
- `Options` has new fields, and its lifetime can no longer be shortened behind a wrapper,
  because `bindings` can hold a function.
- A pixel shader output always has 4 components, as WebGPU needs for an RGBA target.
- `SV_Position.w` in a pixel shader is the w of the vertex shader. WebGPU gives 1 / w.
- Outside of the Direct3D 9 dialect, the values between a vertex and a pixel shader take the
  locations 0, 1, 2 and so on in the order of the source, as in dxc. A pixel shader can leave out
  the last ones. In the Direct3D 9 dialect `TEXCOORDn` still takes n and `COLORn` n + 8.
- `wgslift-syntax`: `Namespace::name` is an `Ident`, `BufferBlock::nested` holds the
  declarations inside a buffer, a cast has the sizes of an array type, `StructDef::base` is
  `bases`, the constant `MAX_TREE_DEPTH` is gone, and `Diagnostic` and `Parsed` are
  `#[non_exhaustive]`. `pp::preprocess_files` and `parser::parse_tokens` take `fxc`, and several
  structs of the tree have new fields.
- More invalid HLSL is an error, as in fxc and dxc: two declarations of a name in one scope,
  writes to `const`, vector conditions, a name before its declaration, reserved words as
  names, a function that does not always return a value, loops that never end, a register of
  the wrong class and `packoffset`s that overlap.

### Added

Shader stages and resources

- Compute shaders: `[numthreads]`, `groupshared`, barriers and the `Interlocked` functions.
- Vertex shaders with instances, vertex pulling and `SV_ClipDistance`; pixel shaders with
  `SV_SampleIndex`, `SV_Coverage`, `SV_PrimitiveID` and `SV_DepthGreaterEqual`.
- `precise` on the position of a vertex shader, as `@invariant`.
- `Texture1D` to `TextureCubeArray`, `Texture2DMS`, `SamplerState` and
  `SamplerComparisonState` with their methods. A texture that is compared is a depth texture.
- `Buffer`, `StructuredBuffer`, `ByteAddressBuffer`, `AppendStructuredBuffer`,
  `ConsumeStructuredBuffer` and `RWTexture1D` to `RWTexture3D`.
- `cbuffer`, `tbuffer`, `ConstantBuffer<T>` and `$Globals` as uniform buffers of their own with the
  byte offsets of Direct3D, `packoffset`, and any type as a member.
- Arrays of resources with a size. Resources and samplers as parameters, in local variables, in
  structs and as results of functions, when the shader leaves no choice which one it is. The
  index of an element can come from another function, and an `if` or a `?:` with a constant
  condition can choose one. `ConstantBuffer<T>` and `TextureBuffer<T>` as parameters.
- `NonUniformResourceIndex`: a sample takes its mip level from before the choice of the texture.
- Wave and quad functions as subgroup functions.

Language

- `Dialect::d3d11()` for shader models 4 and 5 as fxc reads them, and `Dialect::modern()`.
- Templates of functions, methods, structs and aliases, overloaded operators, bit fields, `enum
  class`, `sizeof`, inheritance, interfaces as bases of a struct, methods that are defined
  outside of their struct, `static` methods on an object, and `object.Base::method()`.
- Constant tables with more than 2,047 values, which WGSL does not take in one array.
- Matrices of every type and size, comparisons and `?:` on matrices, and every conversion
  between vectors, matrices, structs and arrays that fxc or dxc allows.
- Constant expressions as in the compiler of the dialect: plain integers have 32 bits in fxc
  and 64 in dxc.
- `case`s that fall into the next one, `#pragma pack_matrix`, effect files with techniques and
  state objects, and the stage macros of dxc.
- 35 more intrinsics, among them the bit casts and bit counts, `f16tof32`, `msad4`, the packed
  byte functions and the coarse and fine derivatives.
- Offsets of texture functions that become constant when a loop is unrolled or a function is
  copied.

Options and reflection

- `entry_points` lists the entry points of a source with their stages.
- `Options::bindings`: groups and bindings in order, from `register`, `space` and
  `[[vk::binding]]`, or from a function. `Options::locations` and `Options::texture_formats` set
  what HLSL leaves open.
- `Options::bounds_checks`, on by default: a read outside of a texture or a buffer gives 0, and a
  write there does nothing, as in Direct3D.
- `Options::input_limit`: a promise about the values of the host that makes shaders of the
  Direct3D 9 dialect faster.
- `Options::target`: WGSL for browsers or for naga, which rejects `enable subgroups;`.
- `Reflection::features` and `Reflection::limits`: what the device needs. The type of a sampler
  says when it cannot filter, as with the depth texture of a shadow map.

Command line

- The stage and the entry point come from the source. `--all-entries`, `--out-dir`, several
  inputs, `-` for the standard input, `--depfile`, `--diagnostics json`, `--deny-warnings`,
  `--uniformity-check`, `--pack-matrix`, `--bindings`, `--shift`, `--location`, `--format`, `--target`,
  `--input-limit`, `--no-bounds-checks`, `--help` and `--version`.
- An exit code for each kind of failure: 1 shader, 2 usage, 3 file, 4 WGSL that naga rejects.
- Each release has the command ready to run, for Linux and macOS on x64 and Arm, and for Windows
  on x64.

Messages

- HLSL that wgslift cannot translate is an error only when the entry point needs it. The
  message names the part and says what is missing. At most 100 errors are reported.
- A warning is about code that the entry point reaches, so a shared header does not add its own.
- A dropped attribute that can change the result, such as `[[vk::push_constant]]`, is a warning.
- A `Buffer<T>` or an `RWBuffer<T>` gives a warning: it has 32 bits for each component in WGSL, so
  the host converts data of another format.
- A storage texture whose format needs an optional feature of WebGPU gives a warning with the name of
  the feature.
- `Diagnostic::unsupported`, also in the JSON, tells such a gap from a mistake in the shader.

### Changed

- `a / b` and `a % b` of uints give 0xffffffff when b is 0, as in Direct3D.
- `ddx`, `ddy` and `fwidth` use the `Coarse` functions of WGSL, because Direct3D takes one
  derivative for each 2x2 quad.
- `isnan`, `isinf` and `isfinite` test the bits, so they are right on every backend. A constant
  infinity or NaN keeps its value outside of the Direct3D 9 dialect.
- `!=` and conditions on floats are true for a NaN, as in Direct3D 11.
- A matrix in a buffer is column-major outside of the Direct3D 9 dialect, as in fxc and dxc.
- A call takes the overload that fxc or dxc takes.
- A constant array in a function with more than four elements, or with matrices, arrays or structs
  as elements, becomes a constant of the module. FXC, which wgpu uses on Direct3D 12 unless it
  finds DXC, fills an array in a function again in each call.
- `Debug` of `Failed`, which `unwrap` prints, shows the messages with their places.
- `Options::predeclare` adds only the items whose names the source uses. An error in another one
  is no longer reported.
- In the Direct3D 9 dialect, a global that the shader reads and writes starts with the value of
  the host, `round` rounds halves up, `isnan` is false, and `x % 0` is 0. A global with a value
  that is not `static` or `uniform` keeps that value, now with a warning.

### Fixed

- The order of side effects: `x + (x = 5)`, `f(a, a = 5)`, `a[i] = i++`, `g * f()`, `next() < 0 ? 0 :
  seed` and `buffer[n] = next()` give the results of fxc and dxc.
- The value of a global can write other variables, as in `static float a = modf(x, b);`, which was
  an error.
- A `static const` local gets its value once, and not each time that the code comes to it.
- Constants that WGSL rejects are folded with the rules of HLSL: `1 << 33`, `2147483647 + 1`,
  `1.0 / N` and `smoothstep(0.5, 0.5, x)`.
- `pow` with a small constant exponent keeps the sign of the base, `fmod` rounds as in
  Direct3D, and `frexp` and `sign` are exact.
- A shift of an `int64_t` or a `uint64_t` by 32 bits or more is an error. It gave the lower half.
- Wide members of a struct in a uniform buffer have the alignment that WGSL demands.
- WGSL that Tint rejected: code after a `return`, the largest `float`, deep expressions, and a
  barrier in a loop with `Options::loop_limit`.
- Stack overflows and quadratic time on long or deeply nested input.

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

[Unreleased]: https://github.com/LargeModGames/wgslift/compare/v0.3.0...HEAD
[0.3.0]: https://github.com/LargeModGames/wgslift/compare/v0.2.0...v0.3.0
[0.2.0]: https://github.com/LargeModGames/wgslift/compare/v0.1.1...v0.2.0
[0.1.1]: https://github.com/LargeModGames/wgslift/compare/v0.1.0...v0.1.1
[0.1.0]: https://github.com/LargeModGames/wgslift/releases/tag/v0.1.0
