# Features

What wgslift does with each feature of HLSL. The test `crates/wgslift/tests/features.rs`
holds this list with a minimal shader for each row. It translates every shader, checks the
state and compares this file, so do not edit the file by hand. After a change of the list:

```sh
WGSLIFT_WRITE_DOCS=1 cargo test -p wgslift --test features
```

- **Dialects** are the rules that the shader is read with: `Dialect::d3d9_legacy()`,
  `Dialect::d3d11()` and `Dialect::modern()`. A dialect that is not named was not tested,
  most often because its Direct3D compiler rejects the source.
- **Parses**: the parser reads the source. This alone is not support.
- **Translates**: the types are checked and WGSL comes out. "Not yet" and "no equivalent"
  are errors with the text that follows; "no equivalent" means that WebGPU has nothing that
  could stand for the feature. Most such code is an error only when the entry point needs
  it. A type or a function that wgslift does not know is an error in the whole file.
- **Validates**: naga accepts the WGSL.
- **Compared with Direct3D**: cases of [the conformance suite](../conformance/README.md)
  that run the feature through FXC or DXC on Direct3D and through wgslift on a GPU, and
  compare all results. The cases in `d3d9/` use the `d3d9` dialect, most in `d3d11/` and a few
  in `modern/` use `d3d11`, and the others use `modern`. The suite needs a GPU, so this
  test checks only that the case exists, is not a known failure and has a dialect of the row.

[semantics.md](semantics.md) says how exact the translation is.

| State | Rows |
| --- | --- |
| Translates, and a case compares it with Direct3D | 155 |
| Translates, and naga validates it | 124 |
| Not yet | 18 |
| No equivalent | 58 |

## Stages

| Feature | Dialects | Stage | Parses | Translates | Validates | Compared with Direct3D |
| --- | --- | --- | --- | --- | --- | --- |
| Pixel shader | d3d9, d3d11, modern | pixel | yes | yes | yes | [d3d9/arithmetic](../conformance/cases/d3d9/arithmetic.hlsl), [modern/arithmetic](../conformance/cases/modern/arithmetic.hlsl) |
| Vertex shader with `POSITION` | d3d9 | vertex | yes | yes | yes | no |
| Vertex shader with `SV_Position` | d3d11, modern | vertex | yes | yes | yes | [vertex/transform](../conformance/cases/vertex/transform.hlsl), [vertex/attribute_sizes](../conformance/cases/vertex/attribute_sizes.hlsl) |
| Compute shader | d3d11, modern | compute | yes | yes | yes | [compute/thread_ids](../conformance/cases/compute/thread_ids.hlsl) |
| Several entry points in one file | d3d11, modern | pixel | yes | yes | yes | no |
| Geometry shader | d3d11, modern | other | yes | **no equivalent**: WebGPU has no geometry and tessellation shaders | | |
| Hull shader | d3d11, modern | other | yes | **no equivalent**: WebGPU has no geometry and tessellation shaders | | |
| Domain shader | d3d11, modern | other | yes | **no equivalent**: WebGPU has no geometry and tessellation shaders | | |
| Mesh shader | modern | other | yes | **no equivalent**: `SetMeshOutputCounts` is not supported: WGSL has no mesh shaders | | |
| Amplification shader | modern | other | yes | **no equivalent**: `DispatchMesh` is not supported: WGSL has no mesh shaders | | |
| Node of a work graph | modern | other | yes | **no equivalent**: unknown type `DispatchNodeInputRecord` | | |

## System values

| Feature | Dialects | Stage | Parses | Translates | Validates | Compared with Direct3D |
| --- | --- | --- | --- | --- | --- | --- |
| `SV_VertexID`, `SV_InstanceID` | d3d11, modern | vertex | yes | yes | yes | [vertex/vertex_ids](../conformance/cases/vertex/vertex_ids.hlsl) |
| `SV_ViewID` | modern | vertex | yes | **no equivalent**: `v` with the semantic SV_ViewID has no equivalent in WebGPU | | |
| `SV_StartVertexLocation` | modern | vertex | yes | **no equivalent**: `v` with the semantic SV_StartVertexLocation has no equivalent in WebGPU | | |
| `SV_StartInstanceLocation` | modern | vertex | yes | **no equivalent**: `v` with the semantic SV_StartInstanceLocation has no equivalent in WebGPU | | |
| `SV_Position` of a vertex shader | d3d11, modern | vertex | yes | yes | yes | [vertex/transform](../conformance/cases/vertex/transform.hlsl) |
| `SV_ClipDistance` and `SV_ClipDistance1` of a vertex shader | d3d11, modern | vertex | yes | yes | yes | no |
| `SV_ClipDistance` of a pixel shader | d3d11, modern | pixel | yes | **no equivalent**: `c` with the semantic SV_ClipDistance has no equivalent in WebGPU | | |
| `SV_RenderTargetArrayIndex` | d3d11, modern | vertex | yes | **no equivalent**: `v` with the semantic SV_RenderTargetArrayIndex has no equivalent in WebGPU | | |
| `SV_ViewportArrayIndex` | d3d11, modern | vertex | yes | **no equivalent**: `v` with the semantic SV_ViewportArrayIndex has no equivalent in WebGPU | | |
| `SV_CullDistance` | d3d11, modern | vertex | yes | **no equivalent**: `v` with the semantic SV_CullDistance has no equivalent in WebGPU | | |
| `SV_ShadingRate` | modern | vertex | yes | **no equivalent**: `i` with the semantic SV_ShadingRate has no equivalent in WebGPU | | |
| `PSIZE` | d3d9 | vertex | yes | yes, with a warning: `s` is dropped: WebGPU draws every point 1 pixel wide | yes | no |
| `SV_Position` of a pixel shader | d3d11, modern | pixel | yes | yes | yes | [modern/front_face](../conformance/cases/modern/front_face.hlsl) |
| `VPOS` | d3d9 | pixel | yes | yes | yes | [d3d9/pixel_position](../conformance/cases/d3d9/pixel_position.hlsl) |
| `VFACE` | d3d9 | pixel | yes | yes | yes | [d3d9/pixel_position](../conformance/cases/d3d9/pixel_position.hlsl) |
| `SV_IsFrontFace` | d3d11, modern | pixel | yes | yes | yes | [modern/front_face](../conformance/cases/modern/front_face.hlsl) |
| `SV_PrimitiveID` | d3d11, modern | pixel | yes | yes | yes | no |
| `SV_SampleIndex`, `SV_Coverage` as an input and an output | d3d11, modern | pixel | yes | yes | yes | no |
| `SV_InnerCoverage` | d3d11, modern | pixel | yes | **no equivalent**: `i` with the semantic SV_InnerCoverage has no equivalent in WebGPU | | |
| `SV_Barycentrics` | modern | pixel | yes | **no equivalent**: `b` with the semantic SV_Barycentrics has no equivalent in WebGPU | | |
| An input without an equivalent that no code reads | d3d11, modern | pixel | yes | yes | yes | no |
| `SV_Target0` to `SV_Target7` | d3d11, modern | pixel | yes | yes | yes | no |
| `COLOR0` to `COLOR3` as outputs | d3d9 | pixel | yes | yes | yes | [d3d9/targets](../conformance/cases/d3d9/targets.hlsl) |
| `SV_Depth` | d3d9, d3d11, modern | pixel | yes | yes | yes | no |
| `DEPTH` | d3d9 | pixel | yes | yes | yes | no |
| `SV_DepthGreaterEqual`, as `SV_Depth` | d3d11, modern | pixel | yes | yes | yes | no |
| `SV_DepthLessEqual`, as `SV_Depth` | d3d11, modern | pixel | yes | yes | yes | no |
| `SV_StencilRef` | d3d11, modern | pixel | yes | **no equivalent**: `s` with the semantic SV_StencilRef has no equivalent in WebGPU | | |
| `SV_DispatchThreadID`, `SV_GroupID`, `SV_GroupThreadID`, `SV_GroupIndex` | d3d11, modern | compute | yes | yes | yes | [compute/thread_ids](../conformance/cases/compute/thread_ids.hlsl) |

## Inputs and outputs

| Feature | Dialects | Stage | Parses | Translates | Validates | Compared with Direct3D |
| --- | --- | --- | --- | --- | --- | --- |
| Structs, nested structs and `out` parameters | d3d9, d3d11, modern | pixel | yes | yes | yes | no |
| One semantic for a struct, an array or a matrix | d3d9, d3d11, modern | pixel | yes | yes | yes | no |
| Integers without `nointerpolation`, and integer targets | d3d11, modern | pixel | yes | yes | yes | no |
| `centroid`, `sample`, `noperspective`, `nointerpolation` | d3d11, modern | pixel | yes | yes | yes | no |
| `uniform` and sampler parameters of the entry point | d3d9, d3d11 | pixel | yes | yes | yes | no |

## Types

| Feature | Dialects | Stage | Parses | Translates | Validates | Compared with Direct3D |
| --- | --- | --- | --- | --- | --- | --- |
| `float`, `int`, `uint`, `bool` and their vectors | d3d9, d3d11, modern | pixel | yes | yes | yes | [modern/conversions](../conformance/cases/modern/conversions.hlsl), [d3d9/int_emulation](../conformance/cases/d3d9/int_emulation.hlsl) |
| `dword`, `unsigned int`, `vector<T, N>`, `matrix<T, R, C>` | d3d11, modern | pixel | yes | yes | yes | no |
| `vector` and `matrix` without arguments, `float1` | d3d9, d3d11, modern | pixel | yes | yes | yes | no |
| `snorm float4`, `unorm float` | d3d11, modern | pixel | yes | yes | yes | no |
| Matrices of floats | d3d9, d3d11, modern | pixel | yes | yes | yes | [d3d9/matrices](../conformance/cases/d3d9/matrices.hlsl), [modern/matrices](../conformance/cases/modern/matrices.hlsl) |
| Matrices with one row or one column | d3d9, d3d11, modern | pixel | yes | yes | yes | [modern/uniform_line_matrix](../conformance/cases/modern/uniform_line_matrix.hlsl), [modern/matrix_column_swizzle](../conformance/cases/modern/matrix_column_swizzle.hlsl) |
| Matrices of integers and bools | d3d11, modern | pixel | yes | yes | yes | [modern/uniform_int_matrix](../conformance/cases/modern/uniform_int_matrix.hlsl), [modern/uniform_bool_matrix](../conformance/cases/modern/uniform_bool_matrix.hlsl) |
| `half` | d3d9, d3d11, modern | pixel | yes | yes | yes | no |
| `min16float`, `min10float`, `min16int`, `min12int`, `min16uint` | d3d11, modern | pixel | yes | yes | yes | no |
| `float16_t`, `int16_t`, `uint16_t`, with 32 bits | modern | pixel | yes | yes, with a warning: `float16_t` is 32-bit in WGSL | yes | [modern/half_bits](../conformance/cases/modern/half_bits.hlsl) |
| `double`, with 32 bits | d3d11, modern | pixel | yes | yes, with a warning: `double` is 32-bit in WGSL | yes | no |
| `int64_t`, `uint64_t`, with 32 bits | modern | pixel | yes | yes, with a warning: `int64_t` is 32-bit in WGSL | yes | no |
| `uint8_t4_packed` | modern | pixel | yes | yes | yes | [compute/packed_types](../conformance/cases/compute/packed_types.hlsl) |
| `int8_t4_packed` | modern | pixel | yes | yes | yes | [compute/packed_types](../conformance/cases/compute/packed_types.hlsl) |
| Arrays, also of arrays | d3d9, d3d11, modern | pixel | yes | yes | yes | [d3d9/arrays](../conformance/cases/d3d9/arrays.hlsl), [modern/arrays](../conformance/cases/modern/arrays.hlsl) |
| Arrays with the size of their value | d3d9, d3d11, modern | pixel | yes | yes | yes | no |
| Constant tables with more than 2,047 values | d3d11, modern | pixel | yes | yes | yes | [modern/constant_tables](../conformance/cases/modern/constant_tables.hlsl) |
| Structs and nested structs | d3d9, d3d11, modern | pixel | yes | yes | yes | [d3d9/structs](../conformance/cases/d3d9/structs.hlsl), [compute/buffer_layouts](../conformance/cases/compute/buffer_layouts.hlsl) |
| Structs without a name | d3d9, d3d11, modern | pixel | yes | yes | yes | no |
| Struct inheritance | d3d11, modern | pixel | yes | yes | yes | [modern/namespaces_and_methods](../conformance/cases/modern/namespaces_and_methods.hlsl) |
| Fields and methods through the name of a base, also as `s.B::a` and `s.B::f()` | modern | pixel | yes | yes | yes | [modern/namespaces_and_methods](../conformance/cases/modern/namespaces_and_methods.hlsl) |
| Classes | d3d11, modern | pixel | yes | yes | yes | no |
| Structs and classes that implement interfaces | d3d11, modern | pixel | yes | yes | yes | no |
| Values of an interface type | d3d11 | pixel | yes | **not yet**: a value of an interface type is not supported yet | | |
| Enums, `enum class` and the type of an enum | modern | pixel | yes | yes | yes | [modern/namespaces_and_methods](../conformance/cases/modern/namespaces_and_methods.hlsl) |
| `typedef` | d3d9, d3d11, modern | pixel | yes | yes | yes | no |
| `using Color = float4;` | modern | pixel | yes | yes | yes | no |
| Struct templates | modern | pixel | yes | yes | yes | [compute/templates](../conformance/cases/compute/templates.hlsl) |
| Specializations of a struct template | modern | pixel | yes | yes | yes | no |
| Alias templates | modern | pixel | yes | yes | yes | [compute/templates](../conformance/cases/compute/templates.hlsl) |
| Bit fields | modern | pixel | yes | yes | yes | [compute/bit_fields](../conformance/cases/compute/bit_fields.hlsl) |
| Resources in local structs and in structs as parameters | d3d11, modern | pixel | yes | yes | yes | [modern/resources_in_structs](../conformance/cases/modern/resources_in_structs.hlsl), [modern/buffers_with_two_names](../conformance/cases/modern/buffers_with_two_names.hlsl) |
| Resources in global structs | d3d11, modern | pixel | yes | **not yet**: a struct with a resource is supported only as a local variable, a parameter or a result | | |

## Expressions

| Feature | Dialects | Stage | Parses | Translates | Validates | Compared with Direct3D |
| --- | --- | --- | --- | --- | --- | --- |
| Arithmetic on scalars and vectors | d3d9, d3d11, modern | pixel | yes | yes | yes | [d3d9/arithmetic](../conformance/cases/d3d9/arithmetic.hlsl), [modern/arithmetic](../conformance/cases/modern/arithmetic.hlsl) |
| Arithmetic on matrices | d3d9, d3d11, modern | pixel | yes | yes | yes | no |
| 0 times infinity is 0 | d3d9 | pixel | yes | yes | yes | [d3d9/legacy_multiply](../conformance/cases/d3d9/legacy_multiply.hlsl) |
| `/` and `%` of integers | d3d9, d3d11, modern | pixel | yes | yes | yes | [modern/integers](../conformance/cases/modern/integers.hlsl), [d3d9/int_modulo](../conformance/cases/d3d9/int_modulo.hlsl) |
| Division of a `uint` by 0 | d3d11, modern | compute | yes | yes | yes | [compute/unsigned_division](../conformance/cases/compute/unsigned_division.hlsl) |
| `%` of floats | d3d9, d3d11, modern | pixel | yes | yes | yes | [modern/modulo](../conformance/cases/modern/modulo.hlsl), [d3d9/float_modulo](../conformance/cases/d3d9/float_modulo.hlsl) |
| Bit operations and shifts | d3d11, modern | compute | yes | yes | yes | [compute/integer_edges](../conformance/cases/compute/integer_edges.hlsl), [modern/integers](../conformance/cases/modern/integers.hlsl) |
| Comparisons of scalars and vectors | d3d9, d3d11, modern | pixel | yes | yes | yes | [modern/any_all](../conformance/cases/modern/any_all.hlsl) |
| Comparisons, `!` and `?:` on matrices | d3d9, d3d11 | pixel | yes | yes | yes | no |
| `&&` and `||` that skip the right side | modern | pixel | yes | yes | yes | [modern/short_circuit](../conformance/cases/modern/short_circuit.hlsl) |
| `?:` that evaluates one side | modern | pixel | yes | yes | yes | [modern/condition_effects](../conformance/cases/modern/condition_effects.hlsl) |
| `&&` and `||` that evaluate both sides | d3d9, d3d11 | pixel | yes | yes | yes | [modern/no_short_circuit](../conformance/cases/modern/no_short_circuit.hlsl), [d3d11/evaluation_order](../conformance/cases/d3d11/evaluation_order.hlsl) |
| `?:` that evaluates both sides | d3d9, d3d11 | pixel | yes | yes | yes | [d3d11/evaluation_order](../conformance/cases/d3d11/evaluation_order.hlsl) |
| `?:` on vectors | d3d9, d3d11 | pixel | yes | yes | yes | [d3d9/branches](../conformance/cases/d3d9/branches.hlsl), [modern/any_all](../conformance/cases/modern/any_all.hlsl) |
| `&&`, `||` and `!` on vectors | d3d9, d3d11 | pixel | yes | yes | yes | no |
| Assignments, `++`, `--` and the comma as values | d3d9, d3d11, modern | pixel | yes | yes | yes | [d3d11/evaluation_order](../conformance/cases/d3d11/evaluation_order.hlsl), [modern/store_order](../conformance/cases/modern/store_order.hlsl) |
| The order of side effects | d3d9, d3d11, modern | pixel | yes | yes | yes | [modern/evaluation_order](../conformance/cases/modern/evaluation_order.hlsl), [modern/effects_in_operands](../conformance/cases/modern/effects_in_operands.hlsl), [modern/calls_in_globals](../conformance/cases/modern/calls_in_globals.hlsl), [modern/store_order](../conformance/cases/modern/store_order.hlsl), [modern/index_order](../conformance/cases/modern/index_order.hlsl), [d3d11/evaluation_order](../conformance/cases/d3d11/evaluation_order.hlsl), [d3d11/effects_in_operands](../conformance/cases/d3d11/effects_in_operands.hlsl), [d3d11/index_order](../conformance/cases/d3d11/index_order.hlsl) |
| Swizzles, also as targets | d3d9, d3d11, modern | pixel | yes | yes | yes | [d3d9/swizzles](../conformance/cases/d3d9/swizzles.hlsl), [modern/swizzles](../conformance/cases/modern/swizzles.hlsl) |
| Swizzles of a scalar | d3d9, d3d11, modern | pixel | yes | yes | yes | no |
| Matrix elements `_m01`, `_12`, `m[i][j]`, also as targets | d3d9, d3d11, modern | pixel | yes | yes | yes | [modern/matrix_elements](../conformance/cases/modern/matrix_elements.hlsl), [modern/matrix_swizzle_write](../conformance/cases/modern/matrix_swizzle_write.hlsl) |
| Computed indexes of vectors, matrices and arrays | d3d9, d3d11, modern | pixel | yes | yes | yes | [modern/arrays](../conformance/cases/modern/arrays.hlsl), [modern/cbuffer_matrices](../conformance/cases/modern/cbuffer_matrices.hlsl) |
| Writes to a vector or a matrix with a computed index | modern | pixel | yes | yes | yes | no |
| Implicit conversions and casts | d3d9, d3d11, modern | pixel | yes | yes | yes | [modern/conversions](../conformance/cases/modern/conversions.hlsl), [d3d11/conversions](../conformance/cases/d3d11/conversions.hlsl) |
| `(S)0` for a struct | d3d9, d3d11, modern | pixel | yes | yes | yes | [compute/struct_functions](../conformance/cases/compute/struct_functions.hlsl) |
| Casts between structs, arrays and vectors | d3d9, d3d11, modern | pixel | yes | yes | yes | [d3d11/conversions](../conformance/cases/d3d11/conversions.hlsl) |
| Initializer lists | d3d9, d3d11, modern | pixel | yes | yes | yes | [modern/arrays](../conformance/cases/modern/arrays.hlsl) |
| Hexadecimal and octal numbers and suffixes | d3d9, d3d11, modern | pixel | yes | yes | yes | [d3d11/constants](../conformance/cases/d3d11/constants.hlsl) |
| Binary numbers, `1ull` and `1.5L` | modern | pixel | yes | yes | yes | no |
| `Length` of an array | d3d9, d3d11 | pixel | yes | yes | yes | no |
| `sizeof` | modern | pixel | yes | yes | yes | [compute/templates](../conformance/cases/compute/templates.hlsl) |

## Statements and attributes

| Feature | Dialects | Stage | Parses | Translates | Validates | Compared with Direct3D |
| --- | --- | --- | --- | --- | --- | --- |
| `if` and `else` | d3d9, d3d11, modern | pixel | yes | yes | yes | [d3d9/branches](../conformance/cases/d3d9/branches.hlsl) |
| `for`, `while`, `do`, `break`, `continue` | d3d9, d3d11, modern | pixel | yes | yes | yes | [d3d9/for_loops](../conformance/cases/d3d9/for_loops.hlsl), [modern/for_loops](../conformance/cases/modern/for_loops.hlsl) |
| A `for` variable that stays visible after the loop | d3d9, d3d11 | pixel | yes | yes | yes | [d3d9/loop_shadowing](../conformance/cases/d3d9/loop_shadowing.hlsl), [d3d11/loop_variables](../conformance/cases/d3d11/loop_variables.hlsl) |
| `switch` | d3d11, modern | pixel | yes | yes | yes | [modern/switch_cases](../conformance/cases/modern/switch_cases.hlsl) |
| A `case` that falls into the next one | modern | pixel | yes | yes | yes | no |
| `discard` | d3d9, d3d11, modern | pixel | yes | yes | yes | no |
| `static` and `const` locals | d3d9, d3d11, modern | pixel | yes | yes | yes | [modern/calls_in_globals](../conformance/cases/modern/calls_in_globals.hlsl), [modern/statics](../conformance/cases/modern/statics.hlsl), [d3d11/statics](../conformance/cases/d3d11/statics.hlsl) |
| `[unroll]`, needed for offsets that change in a loop | d3d11, modern | pixel | yes | yes | yes | [modern/offsets_in_loops](../conformance/cases/modern/offsets_in_loops.hlsl) |
| `[loop]`, `[branch]`, `[flatten]`, `[fastopt]`, `[forcecase]`, `[call]`, without an effect | d3d11, modern | pixel | yes | yes | yes | no |
| `precise`, without an effect | d3d11, modern | pixel | yes | yes | yes | no |
| `precise` position of a vertex shader | d3d11, modern | vertex | yes | yes | yes | no |
| `[earlydepthstencil]`, dropped | d3d11, modern | pixel | yes | yes, with a warning: `earlydepthstencil` has no effect: in WebGPU the depth test works as if it runs after the shader | yes | no |
| `[RootSignature]` and `[shader("pixel")]`, without an effect | modern | pixel | yes | yes | yes | no |
| `[WaveSize]`, without an effect | modern | compute | yes | yes, with a warning: `WaveSize` has no effect: WebGPU chooses the number of lanes | yes | no |
| `[WaveSize]` with a range, without an effect | modern | compute | yes | yes, with a warning: `WaveSize` has no effect: WebGPU chooses the number of lanes | yes | no |
| `[WaveOpsIncludeHelperLanes]`, dropped | modern | pixel | yes | yes, with a warning: `WaveOpsIncludeHelperLanes` has no effect: in WebGPU the device decides if helper lanes count | yes | no |

## Functions

| Feature | Dialects | Stage | Parses | Translates | Validates | Compared with Direct3D |
| --- | --- | --- | --- | --- | --- | --- |
| Overloads | d3d9, d3d11, modern | pixel | yes | yes | yes | [d3d9/sampler_parameters](../conformance/cases/d3d9/sampler_parameters.hlsl), [d3d11/overloads](../conformance/cases/d3d11/overloads.hlsl), [modern/overload_out_parameter](../conformance/cases/modern/overload_out_parameter.hlsl) |
| Prototypes | d3d9, d3d11, modern | pixel | yes | yes | yes | no |
| Overloads that differ only in the precision | d3d11, modern | pixel | yes | yes | yes | no |
| `out` and `inout`, also with parts of a variable | d3d9, d3d11, modern | pixel | yes | yes | yes | [modern/evaluation_order](../conformance/cases/modern/evaluation_order.hlsl), [modern/overload_matrix_swizzle](../conformance/cases/modern/overload_matrix_swizzle.hlsl) |
| `in`, `const` and `uniform` parameters | d3d9, d3d11, modern | pixel | yes | yes | yes | no |
| Arrays as parameters and results | d3d9, d3d11, modern | pixel | yes | yes | yes | no |
| `groupshared` arrays as parameters | modern | compute | yes | yes | yes | no |
| Default arguments | d3d9, d3d11, modern | pixel | yes | yes | yes | [modern/calls_in_globals](../conformance/cases/modern/calls_in_globals.hlsl) |
| Methods and `this` | d3d11, modern | pixel | yes | yes | yes | [compute/struct_functions](../conformance/cases/compute/struct_functions.hlsl), [modern/namespaces_and_methods](../conformance/cases/modern/namespaces_and_methods.hlsl) |
| Methods outside of the struct | d3d11, modern | pixel | yes | yes | yes | no |
| `static` methods and fields | d3d11, modern | pixel | yes | yes | yes | no |
| A `static` method that is called on an object | modern | pixel | yes | yes | yes | [modern/namespaces_and_methods](../conformance/cases/modern/namespaces_and_methods.hlsl) |
| Operators of a struct | modern | pixel | yes | yes | yes | [compute/templates](../conformance/cases/compute/templates.hlsl) |
| Function templates | modern | pixel | yes | yes | yes | [compute/templates](../conformance/cases/compute/templates.hlsl) |
| Namespaces | d3d11, modern | pixel | yes | yes | yes | [modern/namespaces_and_methods](../conformance/cases/modern/namespaces_and_methods.hlsl) |
| `using namespace A;` | modern | pixel | yes | **not yet**: `using namespace` is not supported yet; write the namespace before the names | | |
| `using A::f;` | modern | pixel | yes | **not yet**: `using` of a name is not supported yet; write the namespace before the name | | |
| Textures as parameters | d3d11, modern | pixel | yes | yes | yes | [modern/offsets_in_loops](../conformance/cases/modern/offsets_in_loops.hlsl) |
| Samplers and buffers as parameters, resources as local variables | d3d11, modern | pixel | yes | yes | yes | [modern/resources_in_structs](../conformance/cases/modern/resources_in_structs.hlsl), [modern/buffers_with_two_names](../conformance/cases/modern/buffers_with_two_names.hlsl) |
| Resources as the result of a function and in `out` parameters | d3d11, modern | pixel | yes | yes | yes | [modern/resources_in_structs](../conformance/cases/modern/resources_in_structs.hlsl), [modern/buffers_from_functions](../conformance/cases/modern/buffers_from_functions.hlsl) |
| `get()[p]` on a resource that a function returns | d3d11, modern | pixel | yes | yes | yes | [modern/buffers_from_functions](../conformance/cases/modern/buffers_from_functions.hlsl) |
| Writes to a buffer that a function or `?:` gives, also to a part as in `get()[1].x = 2` | modern | compute | yes | yes | yes | [modern/buffers_from_functions](../conformance/cases/modern/buffers_from_functions.hlsl) |
| Local resources that get their value later | d3d11, modern | pixel | yes | yes | yes | [modern/resources_in_structs](../conformance/cases/modern/resources_in_structs.hlsl) |
| Resource parameters that the function gives another value | d3d11 | pixel | yes | yes | yes | [d3d11/parameters_with_resources](../conformance/cases/d3d11/parameters_with_resources.hlsl) |
| A resource that `if` or `?:` chooses with a constant or a constant local | d3d11, modern | pixel | yes | yes | yes | [modern/buffers_from_functions](../conformance/cases/modern/buffers_from_functions.hlsl) |
| A resource that a constant argument chooses | d3d11, modern | pixel | yes | **not yet**: `a` is not the same resource on every path to this place, or its index is not known here | | |
| Local arrays of resources | d3d11, modern | pixel | yes | yes | yes | [modern/resources_in_structs](../conformance/cases/modern/resources_in_structs.hlsl) |
| `static const` names for a resource | d3d11, modern | pixel | yes | yes | yes | [modern/resources_in_structs](../conformance/cases/modern/resources_in_structs.hlsl) |
| `static` local resources | d3d11 | pixel | yes | **not yet**: a `static` local with a resource is not supported yet | | |
| Local resources that change in a loop | d3d11, modern | pixel | yes | **not yet**: a variable that names another resource in the next pass of a loop is not supported | | |
| `_Static_assert` | modern | pixel | yes | yes | yes | no |
| `extern`, `shared`, `volatile`, `inline` and `export`, without an effect | d3d11, modern | pixel | yes | yes | yes | no |
| A function that shares its name with an intrinsic, as in FXC | d3d9, d3d11 | pixel | yes | yes | yes | no |
| A function that shares its name with an intrinsic, as in DXC | modern | pixel | yes | yes, with a warning: this calls the intrinsic `mul` and not the function, as dxc does | yes | no |

## Preprocessor

| Feature | Dialects | Stage | Parses | Translates | Validates | Compared with Direct3D |
| --- | --- | --- | --- | --- | --- | --- |
| `#define` with parameters and over two lines, `#`, `##`, `#undef` | d3d9, d3d11, modern | pixel | yes | yes | yes | no |
| `#if`, `#ifdef`, `#ifndef`, `#elif`, `#else`, `defined` | d3d9, d3d11, modern | pixel | yes | yes | yes | no |
| `#include` and `#pragma once` | d3d9, d3d11, modern | pixel | yes | yes | yes | no |
| Variadic macros with `__VA_ARGS__` | modern | pixel | yes | yes | yes | no |
| `#warning` | modern | pixel | yes | yes, with a warning: #warning text | yes | no |
| `#line`, `__LINE__`, `#pragma warning` | d3d9, d3d11, modern | pixel | yes | yes | yes | no |
| `#pragma pack_matrix` | d3d9, d3d11, modern | pixel | yes | yes | yes | no |
| `__HLSL_VERSION`, `__hlsl_dx_compiler` | modern | pixel | yes | yes | yes | no |
| `__SHADER_TARGET_STAGE` | modern | pixel | yes | yes | yes | no |
| `__SHADER_TARGET_MAJOR` | modern | pixel | yes | yes | yes | no |
| `__SHADER_TARGET_MINOR` | modern | pixel | yes | yes | yes | no |
| `__SHADER_STAGE_PIXEL` | modern | pixel | yes | yes | yes | no |

## Uniforms and constant buffers

| Feature | Dialects | Stage | Parses | Translates | Validates | Compared with Direct3D |
| --- | --- | --- | --- | --- | --- | --- |
| Global uniforms | d3d9, d3d11, modern | pixel | yes | yes | yes | [d3d9/arithmetic](../conformance/cases/d3d9/arithmetic.hlsl), [modern/smoothstep_edges](../conformance/cases/modern/smoothstep_edges.hlsl) |
| `static` and `static const` globals | d3d9, d3d11, modern | pixel | yes | yes | yes | [modern/calls_in_globals](../conformance/cases/modern/calls_in_globals.hlsl), [modern/statics](../conformance/cases/modern/statics.hlsl), [d3d11/statics](../conformance/cases/d3d11/statics.hlsl) |
| A write to a uniform | d3d9 | pixel | yes | yes | yes | [d3d9/written_global](../conformance/cases/d3d9/written_global.hlsl) |
| `cbuffer` with the layout of Direct3D 10 | d3d11, modern | pixel | yes | yes | yes | [modern/constant_buffer_layout](../conformance/cases/modern/constant_buffer_layout.hlsl) |
| Structs, arrays, matrices and bools in a `cbuffer` | d3d11, modern | pixel | yes | yes | yes | [modern/cbuffer_matrices](../conformance/cases/modern/cbuffer_matrices.hlsl), [modern/uniform_struct_alignment](../conformance/cases/modern/uniform_struct_alignment.hlsl), [modern/uniform_bool_matrix](../conformance/cases/modern/uniform_bool_matrix.hlsl) |
| `ConstantBuffer<T>` | modern | pixel | yes | yes | yes | no |
| `ConstantBuffer<T>` as a parameter or a local variable | modern | pixel | yes | yes | yes | no |
| Arrays of `ConstantBuffer<T>` | modern | pixel | yes | **not yet**: arrays of constant buffers are not supported yet | | |
| `tbuffer` | d3d11, modern | pixel | yes | yes | yes | no |
| `TextureBuffer<T>` | modern | pixel | yes | yes | yes | no |
| `TextureBuffer<T>` as a parameter or a local variable | modern | pixel | yes | yes | yes | no |
| `row_major` and `column_major` | d3d9, d3d11, modern | pixel | yes | yes | yes | [d3d9/matrix_layout](../conformance/cases/d3d9/matrix_layout.hlsl), [modern/cbuffer_matrices](../conformance/cases/modern/cbuffer_matrices.hlsl) |
| `packoffset` | d3d11, modern | pixel | yes | yes | yes | [modern/cbuffer_matrices](../conformance/cases/modern/cbuffer_matrices.hlsl) |
| 16-bit values in buffers | modern | pixel | yes | **not yet**: 16-bit and 64-bit values in buffers are not supported | | |
| 64-bit values in buffers | d3d11, modern | pixel | yes | **not yet**: 16-bit and 64-bit values in buffers are not supported | | |
| Initial values, in the reflection only | d3d11, modern | pixel | yes | yes, with a warning: the value of a uniform is ignored; the host sets it | yes | no |

## Registers and annotations

| Feature | Dialects | Stage | Parses | Translates | Validates | Compared with Direct3D |
| --- | --- | --- | --- | --- | --- | --- |
| `register` for `b`, `t`, `s` and `u` | d3d11, modern | pixel | yes | yes | yes | no |
| `register` for `c` and `s`, also with a profile | d3d9 | pixel | yes | yes | yes | no |
| Register spaces | modern | pixel | yes | yes | yes | no |
| `[[vk::binding]]` | modern | pixel | yes | yes | yes | no |
| `[[vk::image_format]]` | modern | compute | yes | yes | yes | no |
| `[[vk::location]]`, `[[vk::push_constant]]`, without an effect | modern | pixel | yes | yes, with a warning: `vk::push_constant` has no effect: this is a uniform buffer | yes | no |
| `[[vk::constant_id]]`, as a uniform | modern | pixel | yes | yes, with a warning: `vk::constant_id` has no effect: this is not a specialization constant | yes | no |

## Samplers of Direct3D 9

| Feature | Dialects | Stage | Parses | Translates | Validates | Compared with Direct3D |
| --- | --- | --- | --- | --- | --- | --- |
| `tex2D` | d3d9, d3d11 | pixel | yes | yes | yes | [d3d9/texture_filter](../conformance/cases/d3d9/texture_filter.hlsl) |
| `tex1D`, `tex3D`, `texCUBE` | d3d9, d3d11 | pixel | yes | yes | yes | no |
| `tex2Dlod`, `tex3Dlod`, `texCUBElod` | d3d9, d3d11 | pixel | yes | yes | yes | [d3d9/texture_levels](../conformance/cases/d3d9/texture_levels.hlsl), [d3d9/texture_shapes](../conformance/cases/d3d9/texture_shapes.hlsl) |
| `tex2Dbias`, `tex2Dproj` | d3d9, d3d11 | pixel | yes | yes | yes | [d3d9/texture_projection](../conformance/cases/d3d9/texture_projection.hlsl) |
| `tex2Dgrad` | d3d9, d3d11 | pixel | yes | yes | yes | no |
| `tex1Dlod`, and `bias`, `grad`, `proj` for 1D, 3D and cube textures | d3d9, d3d11 | pixel | yes | yes | yes | no |
| `tex2D` with gradients as 4 arguments | d3d9, d3d11 | pixel | yes | yes | yes | no |
| `tex2Dlod` in a vertex shader | d3d9 | vertex | yes | yes | yes | no |
| `sampler` without a shape | d3d9, d3d11 | pixel | yes | yes | yes | [d3d9/sampler_parameters](../conformance/cases/d3d9/sampler_parameters.hlsl) |
| Samplers as parameters and local variables | d3d9, d3d11 | pixel | yes | yes | yes | [d3d9/sampler_parameters](../conformance/cases/d3d9/sampler_parameters.hlsl) |
| Arrays of samplers | d3d9, d3d11 | pixel | yes | yes | yes | no |
| `texture` and `sampler_state`, without the states | d3d9, d3d11 | pixel | yes | yes | yes | no |

## Textures

| Feature | Dialects | Stage | Parses | Translates | Validates | Compared with Direct3D |
| --- | --- | --- | --- | --- | --- | --- |
| `Texture1D`, `Texture2D`, `Texture3D`, `TextureCube` | d3d11, modern | pixel | yes | yes | yes | [modern/texture_objects](../conformance/cases/modern/texture_objects.hlsl), [modern/texture_methods](../conformance/cases/modern/texture_methods.hlsl) |
| `Texture2DArray` | d3d11, modern | pixel | yes | yes | yes | [modern/texture_methods](../conformance/cases/modern/texture_methods.hlsl), [compute/texture_reads](../conformance/cases/compute/texture_reads.hlsl) |
| `Texture1DArray`, `TextureCubeArray` | d3d11, modern | pixel | yes | yes | yes | no |
| `Texture2DMSArray` | d3d11, modern | pixel | yes | **no equivalent**: `Texture2DMSArray` has no equivalent in WGSL | | |
| Textures of integers | d3d11, modern | pixel | yes | yes | yes | [modern/texture_objects](../conformance/cases/modern/texture_objects.hlsl) |
| `Sample` | d3d11, modern | pixel | yes | yes | yes | [modern/texture_objects](../conformance/cases/modern/texture_objects.hlsl), [modern/texture_methods](../conformance/cases/modern/texture_methods.hlsl) |
| `SampleBias` | d3d11, modern | pixel | yes | yes | yes | [modern/texture_bias](../conformance/cases/modern/texture_bias.hlsl) |
| `SampleLevel`, in every stage | d3d11, modern | compute | yes | yes | yes | [compute/texture_reads](../conformance/cases/compute/texture_reads.hlsl), [modern/texture_objects](../conformance/cases/modern/texture_objects.hlsl) |
| `SampleGrad` | d3d11, modern | pixel | yes | yes | yes | [modern/texture_methods](../conformance/cases/modern/texture_methods.hlsl) |
| `SampleCmp` | d3d11, modern | pixel | yes | yes | yes | no |
| `SampleCmpLevelZero` | d3d11, modern | pixel | yes | yes | yes | [modern/texture_objects](../conformance/cases/modern/texture_objects.hlsl), [modern/texture_methods](../conformance/cases/modern/texture_methods.hlsl) |
| `SampleCmp`, `SampleCmpLevelZero` and `GatherCmp` on arrays and cubes | d3d11, modern | pixel | yes | yes | yes | no |
| `SampleCmp` on a `Texture1D` | d3d11, modern | pixel | yes | **no equivalent**: WGSL cannot compare the texels of a 1D texture | | |
| `Sample` in a compute shader | modern | compute | yes | **no equivalent**: `Sample` works only in a pixel shader; use one with a mip level | | |
| `SampleCmpLevel` | modern | pixel | yes | **no equivalent**: `SampleCmpLevel` has no equivalent in WGSL | | |
| `SampleCmpBias` | modern | pixel | yes | **no equivalent**: `SampleCmpBias` has no equivalent in WGSL | | |
| `SampleCmpGrad` | modern | pixel | yes | **no equivalent**: `SampleCmpGrad` has no equivalent in WGSL | | |
| Constant offsets | d3d11, modern | pixel | yes | yes | yes | [modern/texture_methods](../conformance/cases/modern/texture_methods.hlsl), [modern/offsets_in_loops](../conformance/cases/modern/offsets_in_loops.hlsl) |
| The LOD clamp and the status of a texture access | d3d11, modern | pixel | yes | **no equivalent**: WGSL has no LOD clamp and no status of a texture access | | |
| `Gather`, `GatherRed`, `GatherGreen`, `GatherBlue`, `GatherAlpha` | d3d11, modern | pixel | yes | yes | yes | [modern/texture_methods](../conformance/cases/modern/texture_methods.hlsl) |
| `Gather` on arrays and cubes | d3d11, modern | pixel | yes | yes | yes | no |
| `Gather` with an offset or four offsets | d3d11, modern | pixel | yes | yes | yes | [modern/texture_methods](../conformance/cases/modern/texture_methods.hlsl) |
| `GatherCmp`, `GatherCmpRed` | d3d11, modern | pixel | yes | yes | yes | [modern/texture_methods](../conformance/cases/modern/texture_methods.hlsl) |
| `GatherRaw` | modern | pixel | yes | **no equivalent**: `GatherRaw` has no equivalent in WGSL | | |
| `Load` with a level and an offset | d3d11, modern | pixel | yes | yes | yes | [modern/texture_methods](../conformance/cases/modern/texture_methods.hlsl) |
| `Load` with a computed offset | modern | pixel | yes | yes | yes | no |
| `Texture2DMS`: `Load` and `t.sample[i][p]` | d3d11, modern | pixel | yes | yes | yes | no |
| `t[p]` and `t.mips[1][p]` | d3d11, modern | pixel | yes | yes | yes | [modern/texture_methods](../conformance/cases/modern/texture_methods.hlsl) |
| `GetDimensions`, also with floats | d3d11, modern | pixel | yes | yes | yes | [modern/texture_methods](../conformance/cases/modern/texture_methods.hlsl) |
| `GetDimensions` of a `Texture2DMS` | d3d11, modern | pixel | yes | yes | yes | no |
| `GetSamplePosition` | d3d11, modern | pixel | yes | **no equivalent**: `GetSamplePosition` has no equivalent in WGSL | | |
| `CalculateLevelOfDetail` | d3d11, modern | pixel | yes | **no equivalent**: `CalculateLevelOfDetail` has no equivalent in WGSL | | |
| `CalculateLevelOfDetailUnclamped` | d3d11, modern | pixel | yes | **no equivalent**: `CalculateLevelOfDetailUnclamped` has no equivalent in WGSL | | |
| `SamplerState` with states, without their effect | d3d11, modern | pixel | yes | yes | yes | [d3d11/effect_file](../conformance/cases/d3d11/effect_file.hlsl) |
| `RWTexture2DMS` | modern | pixel | yes | **no equivalent**: `RWTexture2DMS` has no equivalent in WGSL | | |
| `FeedbackTexture2D` | modern | pixel | yes | **no equivalent**: `FeedbackTexture2D` has no equivalent in WGSL | | |
| `RWTexture2D`: `[]` and writes | d3d11, modern | compute | yes | yes | yes | [compute/image_reads](../conformance/cases/compute/image_reads.hlsl), [compute/image_formats](../conformance/cases/compute/image_formats.hlsl) |
| `Load` of an `RWTexture2D` | d3d11, modern | compute | yes | yes | yes | no |
| Reads and writes of an `RWTexture2D<float4>` | d3d11, modern | compute | yes | yes, with a warning: `t` is read and written with the format rgba32float, which needs the WebGPU feature `texture-formats-tier2` | yes | no |
| `RWTexture3D`, `RWTexture2DArray` | d3d11, modern | compute | yes | yes | yes | [compute/image_formats](../conformance/cases/compute/image_formats.hlsl) |
| `RWTexture1D`, `RWTexture1DArray` | d3d11, modern | compute | yes | yes | yes | no |
| `RWTexture2D<unorm float4>` | d3d11, modern | compute | yes | yes | yes | [compute/image_formats](../conformance/cases/compute/image_formats.hlsl) |
| `RasterizerOrderedTexture2D` | d3d11, modern | pixel | yes | **no equivalent**: `RasterizerOrderedTexture2D` has no equivalent in WGSL | | |
| `RasterizerOrderedStructuredBuffer` | d3d11, modern | pixel | yes | **no equivalent**: `RasterizerOrderedStructuredBuffer` has no equivalent in WGSL | | |

## Buffers

| Feature | Dialects | Stage | Parses | Translates | Validates | Compared with Direct3D |
| --- | --- | --- | --- | --- | --- | --- |
| `Buffer` | d3d11, modern | compute | yes | yes, with a warning: `Buffer<float>` has 32 bits for each component in WGSL; convert the data if the view has another format | yes | [compute/typed_buffer](../conformance/cases/compute/typed_buffer.hlsl) |
| `RWBuffer` | d3d11, modern | compute | yes | yes, with a warning: `RWBuffer<float>` has 32 bits for each component in WGSL; convert the data if the view has another format | yes | [compute/typed_buffer](../conformance/cases/compute/typed_buffer.hlsl) |
| `Buffer<unorm float4>`, `RWBuffer<float4>`, with 32 bits for each component | d3d11, modern | compute | yes | yes, with a warning: `Buffer<float4>` has 32 bits for each component in WGSL; convert the data if the view has another format | yes | no |
| `StructuredBuffer` | d3d11, modern | compute | yes | yes | yes | [compute/structured_struct](../conformance/cases/compute/structured_struct.hlsl), [compute/structured_float](../conformance/cases/compute/structured_float.hlsl) |
| `RWStructuredBuffer` | d3d11, modern | compute | yes | yes | yes | [compute/structured_struct](../conformance/cases/compute/structured_struct.hlsl), [compute/buffer_layouts](../conformance/cases/compute/buffer_layouts.hlsl) |
| Matrices, arrays and structs in a structured buffer | d3d11, modern | compute | yes | yes | yes | [compute/structured_matrix](../conformance/cases/compute/structured_matrix.hlsl), [compute/buffer_layouts](../conformance/cases/compute/buffer_layouts.hlsl) |
| `IncrementCounter`, `DecrementCounter` | d3d11, modern | compute | yes | yes | yes | no |
| `AppendStructuredBuffer`, `ConsumeStructuredBuffer` | d3d11, modern | compute | yes | yes | yes | no |
| `ByteAddressBuffer`: `Load` to `Load4` | d3d11, modern | compute | yes | yes | yes | [compute/byte_address](../conformance/cases/compute/byte_address.hlsl) |
| `RWByteAddressBuffer`: `Store` to `Store4` | d3d11, modern | compute | yes | yes | yes | [compute/byte_address](../conformance/cases/compute/byte_address.hlsl) |
| `Load<T>` and `Store<T>` | modern | compute | yes | yes | yes | no |
| `GetDimensions` of a buffer | d3d11, modern | compute | yes | yes | yes | no |
| Reads and writes outside of a buffer | d3d11, modern | compute | yes | yes | yes | [compute/out_of_bounds](../conformance/cases/compute/out_of_bounds.hlsl) |
| `globallycoherent`, without an effect | d3d11, modern | compute | yes | yes | yes | no |
| Writable buffers in a pixel shader | d3d11, modern | pixel | yes | yes | yes | no |
| Textures and buffers in a vertex shader | d3d11, modern | vertex | yes | yes, with a warning: `Buffer<float4>` has 32 bits for each component in WGSL; convert the data if the view has another format | yes | [vertex/vertex_textures](../conformance/cases/vertex/vertex_textures.hlsl), [vertex/vertex_ids](../conformance/cases/vertex/vertex_ids.hlsl) |
| Writable buffers in a vertex shader | d3d11, modern | vertex | yes | **no equivalent**: `b` is writable, which WebGPU does not allow in a vertex shader | | |
| Arrays of resources | d3d11, modern | pixel | yes | yes | yes | no |
| Arrays of arrays of resources | d3d11, modern | pixel | yes | **not yet**: nested arrays of resources are not supported | | |
| Computed indexes of resources and `NonUniformResourceIndex` | modern | pixel | yes | yes | yes | no |
| Index of a resource array from a function | modern | pixel | yes | yes | yes | no |
| The same, with a variable that gets a second value | modern | pixel | yes | **not yet**: a resource is not the same resource on every path to this place, or its index is not known here | | |
| Arrays of resources without a size | modern | pixel | yes | **no equivalent**: WebGPU has no resource arrays without a size | | |
| `ResourceDescriptorHeap` | modern | pixel | yes | **no equivalent**: `ResourceDescriptorHeap` has no equivalent in WGSL | | |
| `SamplerDescriptorHeap` | modern | pixel | yes | **no equivalent**: `SamplerDescriptorHeap` has no equivalent in WGSL | | |

## Compute

| Feature | Dialects | Stage | Parses | Translates | Validates | Compared with Direct3D |
| --- | --- | --- | --- | --- | --- | --- |
| `[numthreads]`, also with constants | d3d11, modern | compute | yes | yes | yes | [compute/thread_ids](../conformance/cases/compute/thread_ids.hlsl), [compute/groupshared_sum](../conformance/cases/compute/groupshared_sum.hlsl) |
| `groupshared` scalars and arrays | d3d11, modern | compute | yes | yes | yes | [compute/groupshared_sum](../conformance/cases/compute/groupshared_sum.hlsl), [compute/atomic_signed](../conformance/cases/compute/atomic_signed.hlsl) |
| `groupshared` structs | d3d11, modern | compute | yes | yes | yes | no |
| `GroupMemoryBarrierWithGroupSync` | d3d11, modern | compute | yes | yes | yes | [compute/groupshared_sum](../conformance/cases/compute/groupshared_sum.hlsl), [compute/atomic_signed](../conformance/cases/compute/atomic_signed.hlsl), [compute/barrier_in_loop](../conformance/cases/compute/barrier_in_loop.hlsl) |
| `DeviceMemoryBarrierWithGroupSync`, `AllMemoryBarrierWithGroupSync` | d3d11, modern | compute | yes | yes | yes | no |
| `GroupMemoryBarrier`, `DeviceMemoryBarrier`, `AllMemoryBarrier` | d3d11, modern | compute | yes | yes, with a warning: `GroupMemoryBarrier` also waits for the other threads in WGSL | yes | no |
| `Barrier` | modern | compute | yes | **not yet**: unknown name `UAV_MEMORY` | | |
| `InterlockedAdd`, `And`, `Or`, `Xor`, `Min`, `Max` | d3d11, modern | compute | yes | yes | yes | [compute/atomics](../conformance/cases/compute/atomics.hlsl), [compute/atomic_signed](../conformance/cases/compute/atomic_signed.hlsl) |
| Atomics on members of structs | d3d11, modern | compute | yes | yes | yes | no |
| `InterlockedCompareExchange` | d3d11, modern | compute | yes | yes | yes | [compute/atomics](../conformance/cases/compute/atomics.hlsl) |
| `InterlockedExchange`, `InterlockedCompareStore`, atomics on an `RWBuffer` | d3d11, modern | compute | yes | yes, with a warning: `RWBuffer<uint>` has 32 bits for each component in WGSL; convert the data if the view has another format | yes | no |
| Atomic exchanges of floats | modern | compute | yes | yes | yes | no |
| Atomic methods of `RWByteAddressBuffer` | d3d11, modern | compute | yes | yes | yes | [compute/atomics](../conformance/cases/compute/atomics.hlsl) |
| Signed `InterlockedMin` on an `RWByteAddressBuffer` | d3d11, modern | compute | yes | **not yet**: `InterlockedMin` with an int is not supported on this buffer | | |
| Signed `InterlockedMax` on an `RWByteAddressBuffer` | d3d11, modern | compute | yes | **not yet**: `InterlockedMax` with an int is not supported on this buffer | | |
| Atomics on textures | d3d11, modern | compute | yes | **no equivalent**: WGSL has no atomic operations on textures; use a buffer | | |
| 64-bit atomics | modern | compute | yes | **no equivalent**: `InterlockedAdd64` has no equivalent in WGSL | | |

## Intrinsics

| Feature | Dialects | Stage | Parses | Translates | Validates | Compared with Direct3D |
| --- | --- | --- | --- | --- | --- | --- |
| `abs`, `sign`, `min`, `max`, `clamp`, `saturate` | d3d9, d3d11, modern | pixel | yes | yes | yes | [modern/clamps](../conformance/cases/modern/clamps.hlsl), [modern/rounding](../conformance/cases/modern/rounding.hlsl), [d3d9/blending](../conformance/cases/d3d9/blending.hlsl) |
| `floor`, `ceil`, `round`, `trunc`, `frac`, `fmod` | d3d9, d3d11, modern | pixel | yes | yes | yes | [modern/rounding](../conformance/cases/modern/rounding.hlsl), [modern/modulo](../conformance/cases/modern/modulo.hlsl), [d3d9/rounding](../conformance/cases/d3d9/rounding.hlsl), [d3d9/round_half](../conformance/cases/d3d9/round_half.hlsl) |
| `pow`, `exp`, `exp2`, `log`, `log2`, `log10` | d3d9, d3d11, modern | pixel | yes | yes | yes | [modern/exponentials](../conformance/cases/modern/exponentials.hlsl), [d3d9/abs_domain](../conformance/cases/d3d9/abs_domain.hlsl), [d3d9/pow_of_constants](../conformance/cases/d3d9/pow_of_constants.hlsl) |
| `sqrt`, `rsqrt`, `rcp` | d3d9, d3d11, modern | pixel | yes | yes | yes | [modern/exponentials](../conformance/cases/modern/exponentials.hlsl), [d3d9/abs_domain](../conformance/cases/d3d9/abs_domain.hlsl) |
| `sin`, `cos`, `tan`, `sincos`, `asin`, `acos`, `atan`, `atan2`, `sinh`, `cosh`, `tanh` | d3d9, d3d11, modern | pixel | yes | yes | yes | [modern/trigonometry](../conformance/cases/modern/trigonometry.hlsl), [d3d9/trigonometry](../conformance/cases/d3d9/trigonometry.hlsl), [d3d9/inverse_trigonometry](../conformance/cases/d3d9/inverse_trigonometry.hlsl) |
| `degrees`, `radians`, `ldexp`, `dst`, `D3DCOLORtoUBYTE4` | d3d9, d3d11, modern | pixel | yes | yes | yes | no |
| `lerp`, `step`, `smoothstep` | d3d9, d3d11, modern | pixel | yes | yes | yes | [modern/smoothstep_edges](../conformance/cases/modern/smoothstep_edges.hlsl), [modern/pow_and_lerp_special_values](../conformance/cases/modern/pow_and_lerp_special_values.hlsl), [d3d9/blending](../conformance/cases/d3d9/blending.hlsl) |
| `dot`, `cross`, `length`, `distance`, `normalize` | d3d9, d3d11, modern | pixel | yes | yes | yes | [modern/vectors](../conformance/cases/modern/vectors.hlsl), [d3d9/vectors](../conformance/cases/d3d9/vectors.hlsl), [modern/geometry_forms](../conformance/cases/modern/geometry_forms.hlsl) |
| `reflect`, `refract`, `faceforward` | d3d9, d3d11, modern | pixel | yes | yes | yes | [modern/vectors](../conformance/cases/modern/vectors.hlsl), [modern/geometry_forms](../conformance/cases/modern/geometry_forms.hlsl) |
| `mul`, `transpose`, `determinant` | d3d9, d3d11, modern | pixel | yes | yes | yes | [modern/matrices](../conformance/cases/modern/matrices.hlsl), [d3d9/matrices](../conformance/cases/d3d9/matrices.hlsl) |
| `all`, `any` | d3d9, d3d11, modern | pixel | yes | yes | yes | [modern/any_all](../conformance/cases/modern/any_all.hlsl) |
| `isnan`, `isinf`, `isfinite` | d3d9, d3d11, modern | pixel | yes | yes | yes | [modern/float_classes](../conformance/cases/modern/float_classes.hlsl), [d3d9/float_classes](../conformance/cases/d3d9/float_classes.hlsl) |
| `isnormal` | modern | pixel | yes | yes | yes | [modern/float_is_normal](../conformance/cases/modern/float_is_normal.hlsl) |
| `modf`, `frexp` | d3d9, d3d11, modern | pixel | yes | yes | yes | [modern/modulo](../conformance/cases/modern/modulo.hlsl), [modern/matrix_intrinsics](../conformance/cases/modern/matrix_intrinsics.hlsl) |
| `mad`, `lit` | d3d9, d3d11, modern | pixel | yes | yes | yes | [modern/vectors](../conformance/cases/modern/vectors.hlsl), [modern/geometry_forms](../conformance/cases/modern/geometry_forms.hlsl) |
| `fma`, as one operation or two | d3d11, modern | pixel | yes | yes, with a warning: `double` is 32-bit in WGSL | yes | no |
| `asfloat`, `asint`, `asuint` | d3d11, modern | pixel | yes | yes | yes | [modern/bit_casts](../conformance/cases/modern/bit_casts.hlsl), [modern/nan_bits](../conformance/cases/modern/nan_bits.hlsl) |
| `asfloat16`, `asint16`, `asuint16` | modern | pixel | yes | yes, with a warning: `float16_t` is 32-bit in WGSL | yes | [modern/half_bits](../conformance/cases/modern/half_bits.hlsl) |
| `asdouble` | d3d11, modern | pixel | yes | **no equivalent**: `asdouble` is not supported: WGSL has no 64-bit floats | | |
| `asuint` with three arguments | d3d11, modern | pixel | yes | **no equivalent**: `asuint` is not supported: with three arguments it splits a double, and WGSL has no 64-bit floats | | |
| `f16tof32`, `f32tof16` | d3d11, modern | pixel | yes | yes | yes | [modern/half_floats](../conformance/cases/modern/half_floats.hlsl), [compute/float_to_int](../conformance/cases/compute/float_to_int.hlsl) |
| `countbits`, `reversebits`, `firstbithigh`, `firstbitlow` | d3d11, modern | pixel | yes | yes | yes | [modern/bit_functions](../conformance/cases/modern/bit_functions.hlsl), [modern/bit_intrinsics](../conformance/cases/modern/bit_intrinsics.hlsl) |
| `dot4add_u8packed`, `dot4add_i8packed` | modern | pixel | yes | yes | yes | [modern/packed_dot_products](../conformance/cases/modern/packed_dot_products.hlsl) |
| `dot2add` | modern | pixel | yes | yes, with a warning: `float16_t2` is 32-bit in WGSL | yes | no |
| `pack_u8`, `pack_s8`, `pack_clamp_u8`, `pack_clamp_s8`, `unpack_u8u32`, `unpack_s8s32` | modern | pixel | yes | yes | yes | [modern/packed_bytes](../conformance/cases/modern/packed_bytes.hlsl) |
| `unpack_u8u16`, `unpack_s8s16` | modern | pixel | yes | yes | yes | no |
| `msad4` | d3d11, modern | pixel | yes | yes | yes | [modern/byte_differences](../conformance/cases/modern/byte_differences.hlsl) |
| `AddUint64` | d3d11, modern | pixel | yes | yes | yes | [modern/add_uint64](../conformance/cases/modern/add_uint64.hlsl) |
| `select`, `and`, `or` | modern | pixel | yes | yes | yes | [modern/select_and_or](../conformance/cases/modern/select_and_or.hlsl) |
| `clip` | d3d9, d3d11, modern | pixel | yes | yes | yes | no |
| `ddx`, `ddy`, `fwidth` | d3d9, d3d11, modern | pixel | yes | yes | yes | [modern/derivatives](../conformance/cases/modern/derivatives.hlsl), [modern/derivative_quad](../conformance/cases/modern/derivative_quad.hlsl), [d3d9/derivative_quad](../conformance/cases/d3d9/derivative_quad.hlsl) |
| `ddx_coarse`, `ddy_coarse`, `ddx_fine`, `ddy_fine` | d3d11, modern | pixel | yes | yes | yes | [modern/derivative_forms](../conformance/cases/modern/derivative_forms.hlsl), [modern/fine_derivatives](../conformance/cases/modern/fine_derivatives.hlsl) |
| `ddx` in a compute shader | modern | compute | yes | **no equivalent**: `ddx` works only in a pixel shader | | |
| `EvaluateAttributeAtSample` | d3d11, modern | pixel | yes | **no equivalent**: `EvaluateAttributeAtSample` is not supported: WGSL has the value of an input at one position only | | |
| `EvaluateAttributeCentroid` | d3d11, modern | pixel | yes | **no equivalent**: `EvaluateAttributeCentroid` is not supported: WGSL has the value of an input at one position only | | |
| `EvaluateAttributeSnapped` | d3d11, modern | pixel | yes | **no equivalent**: `EvaluateAttributeSnapped` is not supported: WGSL has the value of an input at one position only | | |
| `GetAttributeAtVertex` | modern | pixel | yes | **no equivalent**: `GetAttributeAtVertex` is not supported: WGSL has no input values of the single vertices | | |
| `GetRenderTargetSampleCount` | d3d11, modern | pixel | yes | **no equivalent**: `GetRenderTargetSampleCount` is not supported: WGSL cannot read the samples of the render target | | |
| `GetRenderTargetSamplePosition` | d3d11, modern | pixel | yes | **no equivalent**: `GetRenderTargetSamplePosition` is not supported: WGSL cannot read the samples of the render target | | |
| `IsHelperLane` | modern | pixel | yes | **no equivalent**: `IsHelperLane` is not supported: WGSL cannot tell the helper invocations from the others | | |
| `CheckAccessFullyMapped` | d3d11, modern | pixel | yes | **no equivalent**: `CheckAccessFullyMapped` is not supported: WGSL has no status of a texture access | | |
| `noise`, for texture shaders only | d3d9 | pixel | yes | **no equivalent**: `noise` is not supported: it exists only in texture shaders (tx_1_0) | | |
| `printf` | d3d11 | compute | yes | **no equivalent**: strings are not supported | | |
| `errorf` | d3d11 | compute | yes | **no equivalent**: strings are not supported | | |
| `abort` | d3d11 | compute | yes | **no equivalent**: `abort` is not supported: WGSL has no debug messages | | |

## Wave and quad functions

| Feature | Dialects | Stage | Parses | Translates | Validates | Compared with Direct3D |
| --- | --- | --- | --- | --- | --- | --- |
| `WaveGetLaneCount`, `WaveGetLaneIndex`, `WaveIsFirstLane` | modern | compute | yes | yes | yes | [compute/waves](../conformance/cases/compute/waves.hlsl) |
| `WaveActiveSum`, `Product`, `Min`, `Max`, `BitAnd`, `BitOr`, `BitXor` | modern | compute | yes | yes | yes | [compute/waves](../conformance/cases/compute/waves.hlsl) |
| `WaveActiveAnyTrue`, `AllTrue`, `AllEqual`, `Ballot`, `CountBits` | modern | compute | yes | yes | yes | [compute/waves](../conformance/cases/compute/waves.hlsl) |
| `WavePrefixSum`, `WavePrefixProduct`, `WavePrefixCountBits` | modern | compute | yes | yes | yes | [compute/waves](../conformance/cases/compute/waves.hlsl) |
| `WaveReadLaneAt`, `WaveReadLaneFirst` | modern | compute | yes | yes | yes | [compute/waves](../conformance/cases/compute/waves.hlsl) |
| `QuadReadAcrossX`, `QuadReadAcrossY`, `QuadReadAcrossDiagonal`, `QuadReadLaneAt` | modern | compute | yes | yes | yes | [compute/waves](../conformance/cases/compute/waves.hlsl) |
| `QuadAny`, `QuadAll` and wave functions in a pixel shader | modern | pixel | yes | yes | yes | no |
| Wave functions in a vertex shader | modern | vertex | yes | **no equivalent**: `WaveActiveSum` does not work in a vertex shader | | |
| `WaveMatch` | modern | compute | yes | **not yet**: `WaveMatch` is not supported: WGSL has no operations for a mask of lanes | | |
| `WaveMultiPrefixSum` | modern | compute | yes | **not yet**: `WaveMultiPrefixSum` is not supported: WGSL has no operations for a mask of lanes | | |
| `WaveMultiPrefixCountBits` | modern | compute | yes | **not yet**: `WaveMultiPrefixCountBits` is not supported: WGSL has no operations for a mask of lanes | | |

## Ray tracing

| Feature | Dialects | Stage | Parses | Translates | Validates | Compared with Direct3D |
| --- | --- | --- | --- | --- | --- | --- |
| `RaytracingAccelerationStructure` | modern | compute | yes | **no equivalent**: `RaytracingAccelerationStructure` has no equivalent in WGSL | | |
| `RayDesc` | modern | compute | yes | **no equivalent**: `RayDesc` has no equivalent in WGSL | | |
| `RayQuery` | modern | compute | yes | **no equivalent**: `RayQuery` has no equivalent in WGSL | | |
| Ray generation, hit and miss shaders | modern | other | yes | **no equivalent**: `DispatchRaysIndex` is not supported: WGSL has no ray tracing | | |

## Effect files

| Feature | Dialects | Stage | Parses | Translates | Validates | Compared with Direct3D |
| --- | --- | --- | --- | --- | --- | --- |
| `technique`, `pass`, without an effect | d3d9, d3d11, modern | pixel | yes | yes | yes | no |
| `technique11`, without an effect | d3d11, modern | pixel | yes | yes | yes | [d3d11/effect_file](../conformance/cases/d3d11/effect_file.hlsl) |
| Annotations, without an effect | d3d9, d3d11 | pixel | yes | yes | yes | [d3d11/effect_file](../conformance/cases/d3d11/effect_file.hlsl) |
| State objects and strings that no code reads | d3d11 | pixel | yes | yes | yes | [d3d11/effect_file](../conformance/cases/d3d11/effect_file.hlsl) |
