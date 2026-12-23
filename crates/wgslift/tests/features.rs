//! The features of HLSL, each with a minimal shader and what wgslift does with it. The
//! test keeps `docs/features.md` true. Write that file again after a change:
//! `WGSLIFT_WRITE_DOCS=1 cargo test -p wgslift --test features`.

use std::collections::HashSet;
use std::fmt::Write;
use std::path::Path;

use naga::valid::{Capabilities, ShaderStages, SubgroupOperationSet, ValidationFlags, Validator};
use wgslift::syntax::{IncludeResolver, Severity, parse};
use wgslift::{Bindings, Dialect, Options, RegisterShifts, Stage, Target, translate};

use Rules::{D3d9, D3d11, Modern};
use Shader::{Compute, Other, Pixel, Vertex};
use State::{NoEquivalent, Parsed, Translated};

/// What wgslift does with a feature.
#[derive(Clone, Copy)]
enum State {
    /// It gives WGSL that naga validates.
    Translated,
    /// It parses, and then gives an error with this text.
    Parsed(&'static str),
    /// The same, and WebGPU has nothing that could stand for the feature.
    NoEquivalent(&'static str),
}

/// A dialect of the shader.
#[derive(Clone, Copy, PartialEq)]
enum Rules {
    D3d9,
    D3d11,
    Modern,
}

/// The stage of `main`.
#[derive(Clone, Copy)]
enum Shader {
    Pixel,
    Vertex,
    Compute,
    /// A stage that WebGPU does not have.
    Other,
}

struct Row {
    feature: &'static str,
    dialects: &'static [Rules],
    stage: Shader,
    state: State,
    /// Files of `conformance/cases` that run the feature on a GPU, with spaces between.
    cases: &'static str,
    source: &'static str,
}

const fn row(
    feature: &'static str,
    dialects: &'static [Rules],
    stage: Shader,
    state: State,
    cases: &'static str,
    source: &'static str,
) -> Row {
    Row {
        feature,
        dialects,
        stage,
        state,
        cases,
        source,
    }
}

const ALL: &[Rules] = &[D3d9, D3d11, Modern];
const D3D9: &[Rules] = &[D3d9];
const FXC: &[Rules] = &[D3d9, D3d11];
const D3D11: &[Rules] = &[D3d11];
const D3D11_UP: &[Rules] = &[D3d11, Modern];
const DXC: &[Rules] = &[Modern];

#[rustfmt::skip]
const GROUPS: &[(&str, &[Row])] = &[
    ("Stages", &[
        row("Pixel shader", ALL, Pixel, Translated, "d3d9/arithmetic modern/arithmetic",
            "float4 main(float4 t : TEXCOORD0) : SV_Target { return t; }"),
        row("Vertex shader with `POSITION`", D3D9, Vertex, Translated, "",
            "float4 main(float4 p : POSITION) : POSITION { return p; }"),
        row("Vertex shader with `SV_Position`", D3D11_UP, Vertex, Translated, "vertex/transform vertex/attribute_sizes",
            "float4 main(float4 p : POSITION) : SV_Position { return p; }"),
        row("Compute shader", D3D11_UP, Compute, Translated, "compute/thread_ids",
            "RWStructuredBuffer<uint> o; [numthreads(4, 1, 1)] void main(uint i : SV_GroupIndex) { o[i] = i; }"),
        row("Several entry points in one file", D3D11_UP, Pixel, Translated, "",
            "float4 vs(float4 p : POSITION) : SV_Position { return p; }\n\
             [numthreads(1, 1, 1)] void cs(uint i : SV_GroupIndex) { GroupMemoryBarrier(); }\n\
             float4 main() : SV_Target { return 1; }"),
        row("Geometry shader", D3D11_UP, Other, NoEquivalent("geometry"), "",
            "struct V { float4 p : SV_Position; };\n\
             [maxvertexcount(3)] void main(triangle V v[3], inout TriangleStream<V> s) { s.Append(v[0]); s.RestartStrip(); }"),
        row("Hull shader", D3D11_UP, Other, NoEquivalent("tessellation"), "",
            "struct V { float4 p : SV_Position; }; struct C { float e[3] : SV_TessFactor; float i : SV_InsideTessFactor; };\n\
             C constants(InputPatch<V, 3> v) { C c = (C)0; return c; }\n\
             [domain(\"tri\")] [partitioning(\"integer\")] [outputtopology(\"triangle_cw\")] [outputcontrolpoints(3)] [patchconstantfunc(\"constants\")]\n\
             V main(InputPatch<V, 3> v, uint i : SV_OutputControlPointID) { return v[i]; }"),
        row("Domain shader", D3D11_UP, Other, NoEquivalent("tessellation"), "",
            "struct V { float4 p : SV_Position; }; struct C { float e[3] : SV_TessFactor; float i : SV_InsideTessFactor; };\n\
             [domain(\"tri\")] V main(C c, float3 b : SV_DomainLocation, const OutputPatch<V, 3> v) { return v[0]; }"),
        row("Mesh shader", DXC, Other, NoEquivalent("mesh"), "",
            "struct V { float4 p : SV_Position; };\n\
             [numthreads(1, 1, 1)] [outputtopology(\"triangle\")]\n\
             void main(out vertices V v[3], out indices uint3 t[1]) { SetMeshOutputCounts(3, 1); v[0].p = 0; t[0] = 0; }"),
        row("Amplification shader", DXC, Other, NoEquivalent("mesh"), "",
            "struct P { uint a; }; groupshared P p;\n\
             [numthreads(1, 1, 1)] void main() { p.a = 1; DispatchMesh(1, 1, 1, p); }"),
        row("Node of a work graph", DXC, Other, NoEquivalent("DispatchNodeInputRecord"), "",
            "struct R { uint3 n : SV_DispatchGrid; }; RWStructuredBuffer<uint> o;\n\
             [Shader(\"node\")] [NodeLaunch(\"broadcasting\")] [NodeMaxDispatchGrid(4, 1, 1)] [numthreads(1, 1, 1)]\n\
             void main(DispatchNodeInputRecord<R> r) { o[0] = r.Get().n.x; }"),
    ]),
    ("System values", &[
        row("`SV_VertexID`, `SV_InstanceID`", D3D11_UP, Vertex, Translated, "vertex/vertex_ids",
            "float4 main(uint i : SV_VertexID, uint k : SV_InstanceID) : SV_Position { return float4(i, k, 0, 1); }"),
        row("`SV_ViewID`", DXC, Vertex, NoEquivalent("SV_ViewID"), "",
            "float4 main(uint v : SV_ViewID) : SV_Position { return v; }"),
        row("`SV_StartVertexLocation`", DXC, Vertex, NoEquivalent("SV_StartVertexLocation"), "",
            "float4 main(int v : SV_StartVertexLocation) : SV_Position { return v; }"),
        row("`SV_StartInstanceLocation`", DXC, Vertex, NoEquivalent("SV_StartInstanceLocation"), "",
            "float4 main(uint v : SV_StartInstanceLocation) : SV_Position { return v; }"),
        row("`SV_Position` of a vertex shader", D3D11_UP, Vertex, Translated, "vertex/transform",
            "void main(float4 p : POSITION, out float4 o : SV_Position) { o = p; }"),
        row("`SV_ClipDistance` and `SV_ClipDistance1` of a vertex shader", D3D11_UP, Vertex, Translated, "",
            "void main(float4 p : POSITION, out float4 o : SV_Position, out float2 c : SV_ClipDistance, out float d : SV_ClipDistance1) { o = p; c = p.xy; d = 1; }"),
        row("`SV_ClipDistance` of a pixel shader", D3D11_UP, Pixel, NoEquivalent("SV_ClipDistance"), "",
            "float4 main(float4 p : SV_Position, float2 c : SV_ClipDistance) : SV_Target { return c.xyxy; }"),
        row("`SV_RenderTargetArrayIndex`", D3D11_UP, Vertex, NoEquivalent("SV_RenderTargetArrayIndex"), "",
            "void main(float4 p : POSITION, out float4 o : SV_Position, out uint v : SV_RenderTargetArrayIndex) { o = p; v = 1; }"),
        row("`SV_ViewportArrayIndex`", D3D11_UP, Vertex, NoEquivalent("SV_ViewportArrayIndex"), "",
            "void main(float4 p : POSITION, out float4 o : SV_Position, out uint v : SV_ViewportArrayIndex) { o = p; v = 1; }"),
        row("`SV_CullDistance`", D3D11_UP, Vertex, NoEquivalent("SV_CullDistance"), "",
            "void main(float4 p : POSITION, out float4 o : SV_Position, out float v : SV_CullDistance) { o = p; v = 1; }"),
        row("`SV_ShadingRate`", DXC, Vertex, NoEquivalent("SV_ShadingRate"), "",
            "void main(float4 p : POSITION, out float4 o : SV_Position, out uint i : SV_ShadingRate) { o = p; i = 1; }"),
        row("`PSIZE`", D3D9, Vertex, Translated, "",
            "void main(float4 p : POSITION, out float4 o : POSITION, out float s : PSIZE) { o = p; s = 1; }"),
        row("`SV_Position` of a pixel shader", D3D11_UP, Pixel, Translated, "modern/front_face",
            "float4 main(float4 p : SV_Position) : SV_Target { return p; }"),
        row("`VPOS`", D3D9, Pixel, Translated, "d3d9/pixel_position",
            "float4 main(float2 p : VPOS) : COLOR0 { return p.xyxy; }"),
        row("`VFACE`", D3D9, Pixel, Translated, "d3d9/pixel_position",
            "float4 main(float f : VFACE) : COLOR0 { return f; }"),
        row("`SV_IsFrontFace`", D3D11_UP, Pixel, Translated, "modern/front_face",
            "float4 main(bool f : SV_IsFrontFace) : SV_Target { return f; }"),
        row("`SV_PrimitiveID`", D3D11_UP, Pixel, Translated, "",
            "float4 main(uint i : SV_PrimitiveID) : SV_Target { return i; }"),
        row("`SV_SampleIndex`, `SV_Coverage` as an input and an output", D3D11_UP, Pixel, Translated, "",
            "float4 main(uint k : SV_SampleIndex, uint i : SV_Coverage, out uint o : SV_Coverage) : SV_Target { o = i & 1; return k; }"),
        row("`SV_InnerCoverage`", D3D11_UP, Pixel, NoEquivalent("SV_InnerCoverage"), "",
            "float4 main(uint i : SV_InnerCoverage) : SV_Target { return i; }"),
        row("`SV_Barycentrics`", DXC, Pixel, NoEquivalent("SV_Barycentrics"), "",
            "float4 main(float3 b : SV_Barycentrics) : SV_Target { return b.xyzz; }"),
        row("An input without an equivalent that no code reads", D3D11_UP, Pixel, Translated, "",
            "float4 main(uint i : SV_RenderTargetArrayIndex) : SV_Target { return 1; }"),
        row("`SV_Target0` to `SV_Target7`", D3D11_UP, Pixel, Translated, "",
            "void main(out float4 a : SV_Target0, out float4 b : SV_Target1, out float4 c : SV_Target2, out float4 d : SV_Target3, out float4 e : SV_Target4, out float4 f : SV_Target5, out float4 g : SV_Target6, out float4 h : SV_Target7) { a = b = c = d = 1; e = f = g = h = 2; }"),
        row("`COLOR0` to `COLOR3` as outputs", D3D9, Pixel, Translated, "d3d9/targets",
            "void main(out float4 a : COLOR0, out float4 b : COLOR1, out float4 c : COLOR2, out float4 d : COLOR3) { a = b = 1; c = d = 2; }"),
        row("`SV_Depth`", ALL, Pixel, Translated, "",
            "void main(out float4 c : SV_Target, out float d : SV_Depth) { c = 1; d = 0.5; }"),
        row("`DEPTH`", D3D9, Pixel, Translated, "",
            "void main(out float4 c : COLOR0, out float d : DEPTH) { c = 1; d = 0.5; }"),
        row("`SV_DepthGreaterEqual`, as `SV_Depth`", D3D11_UP, Pixel, Translated, "",
            "void main(out float4 c : SV_Target, out float d : SV_DepthGreaterEqual) { c = 1; d = 0.5; }"),
        row("`SV_DepthLessEqual`, as `SV_Depth`", D3D11_UP, Pixel, Translated, "",
            "void main(out float4 c : SV_Target, out float d : SV_DepthLessEqual) { c = 1; d = 0.5; }"),
        row("`SV_StencilRef`", D3D11_UP, Pixel, NoEquivalent("SV_StencilRef"), "",
            "void main(out float4 c : SV_Target, out uint s : SV_StencilRef) { c = 1; s = 1; }"),
        row("`SV_DispatchThreadID`, `SV_GroupID`, `SV_GroupThreadID`, `SV_GroupIndex`", D3D11_UP, Compute, Translated, "compute/thread_ids",
            "RWStructuredBuffer<uint> o; [numthreads(4, 2, 2)]\n\
             void main(uint3 a : SV_DispatchThreadID, uint3 b : SV_GroupID, uint3 c : SV_GroupThreadID, uint d : SV_GroupIndex) { o[d] = a.x + b.y + c.z; }"),
    ]),
    ("Inputs and outputs", &[
        row("Structs, nested structs and `out` parameters", ALL, Pixel, Translated, "",
            "struct A { float2 uv : TEXCOORD0; }; struct I { A a; float4 c : COLOR0; }; struct O { float4 c : SV_Target; }; void main(I i, out O o) { o.c = i.c * i.a.uv.x; }"),
        row("One semantic for a struct, an array or a matrix", ALL, Pixel, Translated, "",
            "struct S { float2 a, b; }; float4 main(S s : TEXCOORD0, float2 t[2] : TEXCOORD2, float2x2 m : TEXCOORD4) : SV_Target { return float4(s.b, t[1] + m[1]); }"),
        row("Integers without `nointerpolation`, and integer targets", D3D11_UP, Pixel, Translated, "",
            "uint4 main(int2 i : INDEX, nointerpolation uint k : K) : SV_Target { return i.xyxy + k; }"),
        row("`centroid`, `sample`, `noperspective`, `nointerpolation`", D3D11_UP, Pixel, Translated, "",
            "float4 main(centroid float a : A, sample float b : B, noperspective float c : C, nointerpolation float d : D) : SV_Target { return float4(a, b, c, d); }"),
        row("`uniform` and sampler parameters of the entry point", FXC, Pixel, Translated, "",
            "float4 main(float4 t : TEXCOORD0, uniform float k, uniform sampler2D s) : SV_Target { return tex2D(s, t.xy) * k; }"),
    ]),
    ("Types", &[
        row("`float`, `int`, `uint`, `bool` and their vectors", ALL, Pixel, Translated, "modern/conversions d3d9/int_emulation",
            "float4 main(float4 t : TEXCOORD0) : SV_Target { int2 i = t.xy; uint u = abs(i.x); bool3 b = t.xyz > 0; return (float)u + b.x + i.y; }"),
        row("`dword`, `unsigned int`, `vector<T, N>`, `matrix<T, R, C>`", D3D11_UP, Pixel, Translated, "",
            "float4 main(float4 t : TEXCOORD0) : SV_Target { dword d = 1; unsigned int u = d; vector<float, 4> v = t; matrix<float, 4, 4> m = u; return mul(m, v); }"),
        row("`vector` and `matrix` without arguments, `float1`", ALL, Pixel, Translated, "",
            "float4 main(float4 t : TEXCOORD0) : SV_Target { vector v = t; matrix m = 1; float1 a = t.x; return mul(v, m) * a; }"),
        row("`snorm float4`, `unorm float`", D3D11_UP, Pixel, Translated, "",
            "float4 main(float4 t : TEXCOORD0) : SV_Target { snorm float4 a = t; unorm float b = t.x; return a * b; }"),
        row("Matrices of floats", ALL, Pixel, Translated, "d3d9/matrices modern/matrices",
            "float3x4 m; float4 main(float4 t : TEXCOORD0) : SV_Target { return mul(t.xyz, m) + m[2]; }"),
        row("Matrices with one row or one column", ALL, Pixel, Translated, "modern/uniform_line_matrix modern/matrix_column_swizzle",
            "float4 main(float4 t : TEXCOORD0) : SV_Target { float1x3 a = t.xyz; float3x1 b = t.xyz; return mul(a, b)[0].x + mul(b, a)[2].xyzz; }"),
        row("Matrices of integers and bools", D3D11_UP, Pixel, Translated, "modern/uniform_int_matrix modern/uniform_bool_matrix",
            "float4 main(float4 t : TEXCOORD0) : SV_Target { int2x2 m = int2x2(1, 2, 3, 4); bool2x2 b = m > 2; return float4(m) * float4(b); }"),
        row("`half`", ALL, Pixel, Translated, "",
            "float4 main(half4 t : TEXCOORD0) : SV_Target { half h = t.x; return h; }"),
        row("`min16float`, `min10float`, `min16int`, `min12int`, `min16uint`", D3D11_UP, Pixel, Translated, "",
            "float4 main(min16float4 t : TEXCOORD0) : SV_Target { min10float a = t.x; min16int b = 2; min12int c = 3; min16uint d = 4; return a * b * c * d; }"),
        row("`float16_t`, `int16_t`, `uint16_t`, with 32 bits", DXC, Pixel, Translated, "modern/half_bits",
            "float4 main(float4 t : TEXCOORD0) : SV_Target { float16_t a = (float16_t)t.x; int16_t b = 2; uint16_t c = 3; return a * b * c; }"),
        row("`double`, with 32 bits", D3D11_UP, Pixel, Translated, "",
            "float4 main(float4 t : TEXCOORD0) : SV_Target { double d = t.x; return (float)(d * 2); }"),
        row("`int64_t`, `uint64_t`, with 32 bits", DXC, Pixel, Translated, "",
            "float4 main(float4 t : TEXCOORD0) : SV_Target { int64_t a = (int)t.x; uint64_t b = 2; return (float)(a + b); }"),
        row("`uint8_t4_packed`", DXC, Pixel, Translated, "compute/packed_types",
            "float4 main(nointerpolation uint4 t : T) : SV_Target { uint8_t4_packed p = pack_u8(t); return (uint)p; }"),
        row("`int8_t4_packed`", DXC, Pixel, Translated, "compute/packed_types",
            "float4 main(nointerpolation int4 t : T) : SV_Target { int8_t4_packed p = pack_s8(t); return (uint)p; }"),
        row("Arrays, also of arrays", ALL, Pixel, Translated, "d3d9/arrays modern/arrays",
            "float4 main(float4 t : TEXCOORD0) : SV_Target { float a[2][3] = { 1, 2, 3, 4, 5, 6 }; a[1][2] = t.x; return a[(int)t.y][1]; }"),
        row("Arrays with the size of their value", ALL, Pixel, Translated, "",
            "static const float a[] = { 1, 2, 3 }; float4 main(float4 t : TEXCOORD0) : SV_Target { return a[(int)t.x]; }"),
        row("Constant tables with more than 2,047 values", D3D11_UP, Pixel, Translated, "modern/constant_tables",
            "#define A(i) i, i + 1, i + 2, i + 3\n#define B(i) A(i), A(i + 4), A(i + 8), A(i + 12)\n#define C(i) B(i), B(i + 16), B(i + 32), B(i + 48)\n#define D(i) C(i), C(i + 64), C(i + 128), C(i + 192)\nstatic const int t[2304] = { D(0), D(256), D(512), D(768), D(1024), D(1280), D(1536), D(1792), D(2048) }; float4 main(float4 p : SV_Position) : SV_Target { return t[(uint)p.x]; }"),
        row("Structs and nested structs", ALL, Pixel, Translated, "d3d9/structs compute/buffer_layouts",
            "struct I { float x; }; struct S { I a; float b[2]; }; float4 main(float4 t : TEXCOORD0) : SV_Target { S s; s.a.x = t.x; s.b[0] = 1; s.b[1] = 2; return s.a.x + s.b[1]; }"),
        row("Structs without a name", ALL, Pixel, Translated, "",
            "struct S { struct { float x; } a; }; float4 main(float4 t : TEXCOORD0) : SV_Target { S s; s.a.x = t.x; return s.a.x; }"),
        row("Struct inheritance", D3D11_UP, Pixel, Translated, "modern/namespaces_and_methods",
            "struct A { float a; }; struct B : A { float b; }; float4 main() : SV_Target { B b = { 1, 2 }; return b.a + b.b; }"),
        row("Fields and methods through the name of a base, also as `s.B::a` and `s.B::f()`", DXC, Pixel, Translated, "modern/namespaces_and_methods",
            "struct B { float a; void f() { a *= 2; } }; struct S : B { float c; void g() { B::a = 3; B::f(); c = B::a; } }; float4 main() : SV_Target { S s = (S)0; s.g(); s.B::a += 1; s.B::f(); return s.c + s.B::a; }"),
        row("Classes", D3D11_UP, Pixel, Translated, "",
            "class C { float a; float get() { return a; } }; float4 main() : SV_Target { C c; c.a = 1; return c.get(); }"),
        row("Structs and classes that implement interfaces", D3D11_UP, Pixel, Translated, "",
            "interface I { float get(); }; class C : I { float get() { return 1; } }; float4 main() : SV_Target { C c; return c.get(); }"),
        row("Values of an interface type", D3D11, Pixel, Parsed("a value of an interface type"), "",
            "interface I { float get(); }; class C : I { float get() { return 1; } }; float f(I i) { return i.get(); } float4 main() : SV_Target { C c; return f(c); }"),
        row("Enums, `enum class` and the type of an enum", DXC, Pixel, Translated, "modern/namespaces_and_methods",
            "enum A { ONE = 1, TWO }; enum class B : uint { X = 3 }; float4 main() : SV_Target { A a = TWO; return a + (uint)B::X; }"),
        row("`typedef`", ALL, Pixel, Translated, "",
            "typedef float2 Pair[2]; float4 main(float4 t : TEXCOORD0) : SV_Target { Pair p = { t.xy, t.zw }; return p[1].xyxy; }"),
        row("`using Color = float4;`", DXC, Pixel, Translated, "",
            "using Color = float4; Color main() : SV_Target { Color c = 1; return c; }"),
        row("Struct templates", DXC, Pixel, Translated, "compute/templates",
            "template<typename T, int N> struct S { T a[N]; }; float4 main() : SV_Target { S<float, 2> s; s.a[1] = 1; return s.a[1]; }"),
        row("Specializations of a struct template", DXC, Pixel, Translated, "",
            "template<typename T> struct S { T a; }; template<> struct S<int> { int b; }; float4 main() : SV_Target { S<float> s; s.a = 1; S<int> t; t.b = 2; return s.a + t.b; }"),
        row("Alias templates", DXC, Pixel, Translated, "compute/templates",
            "template<int N> using V = vector<float, N>; float4 main() : SV_Target { V<4> v = 1; return v; }"),
        row("Bit fields", DXC, Pixel, Translated, "compute/bit_fields",
            "struct S { uint a : 4; uint b : 28; }; float4 main() : SV_Target { S s = (S)0; s.a = 3; return s.a; }"),
        row("Resources in local structs and in structs as parameters", D3D11_UP, Pixel, Translated, "modern/resources_in_structs modern/buffers_with_two_names",
            "struct S { Texture2D t; SamplerState s; float4 c; }; Texture2D t; SamplerState s; float4 f(S a, float2 p) { return a.t.Sample(a.s, p) * a.c; } float4 main(float2 p : P) : SV_Target { S a; a.t = t; a.s = s; a.c = 2; return f(a, p); }"),
        row("Resources in global structs", D3D11_UP, Pixel, Parsed("a struct with a resource is supported only as"), "",
            "struct S { Texture2D t; float4 c; }; S g; float4 main() : SV_Target { return g.t.Load(int3(0, 0, 0)) * g.c; }"),
    ]),
    ("Expressions", &[
        row("Arithmetic on scalars and vectors", ALL, Pixel, Translated, "d3d9/arithmetic modern/arithmetic",
            "float4 main(float4 t : TEXCOORD0) : SV_Target { return -t * 2 + t.x / (t.y - 3); }"),
        row("Arithmetic on matrices", ALL, Pixel, Translated, "",
            "float2x2 m, n; float4 main(float4 t : TEXCOORD0) : SV_Target { float2x2 a = m * n + m / 2; a++; a *= m; return float4(-a); }"),
        row("0 times infinity is 0", D3D9, Pixel, Translated, "d3d9/legacy_multiply",
            "float a, b; float4 main() : COLOR0 { return a * b; }"),
        row("`/` and `%` of integers", ALL, Pixel, Translated, "modern/integers d3d9/int_modulo",
            "float4 main(float4 t : TEXCOORD0) : SV_Target { int a = t.x; int b = t.y; return a / b + a % b; }"),
        row("Division of a `uint` by 0", D3D11_UP, Compute, Translated, "compute/unsigned_division",
            "RWStructuredBuffer<uint> o; [numthreads(1, 1, 1)] void main() { o[0] = o[1] / o[2] + o[1] % o[2]; }"),
        row("`%` of floats", ALL, Pixel, Translated, "modern/modulo d3d9/float_modulo",
            "float4 main(float4 t : TEXCOORD0) : SV_Target { return t.x % t.y; }"),
        row("Bit operations and shifts", D3D11_UP, Compute, Translated, "compute/integer_edges modern/integers",
            "RWStructuredBuffer<int> o; [numthreads(1, 1, 1)] void main() { o[0] = (~o[1] & 7 | o[2] ^ 1) << o[3] >> 2; }"),
        row("Comparisons of scalars and vectors", ALL, Pixel, Translated, "modern/any_all",
            "float4 main(float4 t : TEXCOORD0) : SV_Target { bool4 b = t < t.yxwz; return b.x + (t.x == 1); }"),
        row("Comparisons, `!` and `?:` on matrices", FXC, Pixel, Translated, "",
            "float2x2 m; float4 main(float4 t : TEXCOORD0) : SV_Target { float2x2 n = m > 1 ? m : -m; return float4(n) + all(m == n) + any(!m); }"),
        row("`&&` and `||` that skip the right side", DXC, Pixel, Translated, "modern/short_circuit",
            "static int n; bool f() { n++; return true; } float4 main(float4 t : TEXCOORD0) : SV_Target { bool b = t.x > 0 && f(); return b ? n : 2; }"),
        row("`?:` that evaluates one side", DXC, Pixel, Translated, "modern/condition_effects",
            "static int n; float f() { return ++n; } float4 main(float4 t : TEXCOORD0) : SV_Target { float x = t.x > 0 ? f() : f() + f(); return x + n; }"),
        row("`&&` and `||` that evaluate both sides", FXC, Pixel, Translated, "modern/no_short_circuit d3d11/evaluation_order",
            "static int n; bool f() { n++; return true; } float4 main(float4 t : TEXCOORD0) : SV_Target { bool b = t.x > 0 && f(); return b ? n : 2; }"),
        row("`?:` that evaluates both sides", FXC, Pixel, Translated, "d3d11/evaluation_order",
            "static int n; float f() { return ++n; } float4 main(float4 t : TEXCOORD0) : SV_Target { float x = t.x > 0 ? f() : f() + f(); return x + n; }"),
        row("`?:` on vectors", FXC, Pixel, Translated, "d3d9/branches modern/any_all",
            "float4 main(float4 t : TEXCOORD0) : SV_Target { return t > 0 ? t : -t; }"),
        row("`&&`, `||` and `!` on vectors", FXC, Pixel, Translated, "",
            "float4 main(float4 t : TEXCOORD0) : SV_Target { return t > 0 && t.yxwz > 0 || !t; }"),
        row("Assignments, `++`, `--` and the comma as values", ALL, Pixel, Translated, "d3d11/evaluation_order modern/store_order",
            "float4 main(float4 t : TEXCOORD0) : SV_Target { float a = t.x++; float b = (a -= 1, --a); return a + b + (t.y = t.x); }"),
        row("The order of side effects", ALL, Pixel, Translated, "modern/evaluation_order modern/effects_in_operands modern/calls_in_globals modern/store_order modern/index_order d3d11/evaluation_order d3d11/effects_in_operands d3d11/index_order",
            "static float g = 1; float f() { return g += 1; } float4 main() : SV_Target { return g * f() + f(); }"),
        row("Swizzles, also as targets", ALL, Pixel, Translated, "d3d9/swizzles modern/swizzles",
            "float4 main(float4 t : TEXCOORD0) : SV_Target { t.zx = t.xz * 2; t.rg += 1; return t.xxxx + t.abgr; }"),
        row("Swizzles of a scalar", ALL, Pixel, Translated, "",
            "float4 main(float4 t : TEXCOORD0) : SV_Target { float a = t.x; return a.xxxx + (a + 1).rrrr; }"),
        row("Matrix elements `_m01`, `_12`, `m[i][j]`, also as targets", ALL, Pixel, Translated, "modern/matrix_elements modern/matrix_swizzle_write",
            "float4 main(float4 t : TEXCOORD0) : SV_Target { float2x2 m = float2x2(t); m._m01_m10 = m._21_12; m[1][1] = 3; return float4(m[0], m._11_22); }"),
        row("Computed indexes of vectors, matrices and arrays", ALL, Pixel, Translated, "modern/arrays modern/cbuffer_matrices",
            "float4x4 m; float a[4]; float4 main(float4 t : TEXCOORD0) : SV_Target { int i = t.x; return m[i] + t[i] + a[i]; }"),
        row("Writes to a vector or a matrix with a computed index", DXC, Pixel, Translated, "",
            "uint i; float4 main(float4 t : TEXCOORD0) : SV_Target { float2x4 m = 0; m[i] = t; t[i] = 1; return t + m[1]; }"),
        row("Implicit conversions and casts", ALL, Pixel, Translated, "modern/conversions d3d11/conversions",
            "float4 main(float4 t : TEXCOORD0) : SV_Target { int i = t.x; float2 v = (float2)t; bool b = i; return float4(v, (float)i, b); }"),
        row("`(S)0` for a struct", ALL, Pixel, Translated, "compute/struct_functions",
            "struct S { float a; float3 b; }; float4 main(float4 t : TEXCOORD0) : SV_Target { S s = (S)0; s.a = t.x; return s.a + s.b.x; }"),
        row("Casts between structs, arrays and vectors", ALL, Pixel, Translated, "d3d11/conversions",
            "struct S { float a; float3 b; }; float4 main(float4 t : TEXCOORD0) : SV_Target { S s = (S)t; float a[4] = (float[4])s; return (float4)s + a[2]; }"),
        row("Initializer lists", ALL, Pixel, Translated, "modern/arrays",
            "struct S { float2 a; int b[2]; }; float4 main(float4 t : TEXCOORD0) : SV_Target { S s = { t.xy, 1, 2 }; return s.a.x + s.b[1]; }"),
        row("Hexadecimal and octal numbers and suffixes", ALL, Pixel, Translated, "d3d11/constants",
            "float4 main() : SV_Target { return 0x10 + 010 + 1u + 2L + 1.5f + .5h + 1e-3; }"),
        row("Binary numbers, `1ull` and `1.5L`", DXC, Pixel, Translated, "",
            "float4 main() : SV_Target { return 0b101 + (float)1ull + (float)1.5L; }"),
        row("`Length` of an array", FXC, Pixel, Translated, "",
            "static const float a[3] = { 1, 2, 3 }; float4 main() : SV_Target { return a.Length; }"),
        row("`sizeof`", DXC, Pixel, Translated, "compute/templates",
            "float4 main() : SV_Target { return sizeof(float3); }"),
    ]),
    ("Statements and attributes", &[
        row("`if` and `else`", ALL, Pixel, Translated, "d3d9/branches",
            "float4 main(float4 t : TEXCOORD0) : SV_Target { if (t.x > 0) return 1; else if (t.y > 0) t.z = 2; return t; }"),
        row("`for`, `while`, `do`, `break`, `continue`", ALL, Pixel, Translated, "d3d9/for_loops modern/for_loops",
            "float4 main(float4 t : TEXCOORD0) : SV_Target { for (int i = 0; i < 9; i++) { if (i > t.x) break; if (i == 3) continue; t.y += i; } int n = 5; while (n > 2) n--; do { n++; } while (n < 4); return t * n; }"),
        row("A `for` variable that stays visible after the loop", FXC, Pixel, Translated, "d3d9/loop_shadowing d3d11/loop_variables",
            "float4 main(float4 t : TEXCOORD0) : SV_Target { for (int i = 0; i < 3; i++) t.x += i; return t * i; }"),
        row("`switch`", D3D11_UP, Pixel, Translated, "modern/switch_cases",
            "float4 main(float4 t : TEXCOORD0) : SV_Target { switch ((int)t.x) { case 0: case 1: return 1; case 2: t.y = 3; break; default: break; } return t; }"),
        row("A `case` that falls into the next one", DXC, Pixel, Translated, "",
            "float4 main(float4 t : TEXCOORD0) : SV_Target { switch ((int)t.x) { case 0: t.y = 1; case 1: t.z = 2; break; default: break; } return t; }"),
        row("`discard`", ALL, Pixel, Translated, "",
            "float4 main(float4 t : TEXCOORD0) : SV_Target { if (t.x < 0) discard; return t; }"),
        row("`static` and `const` locals", ALL, Pixel, Translated, "modern/calls_in_globals modern/statics d3d11/statics",
            "float4 main(float4 t : TEXCOORD0) : SV_Target { static float s = 2; const float c = t.x; s += c; return s; }"),
        row("`[unroll]`, needed for offsets that change in a loop", D3D11_UP, Pixel, Translated, "modern/offsets_in_loops",
            "Texture2D t; SamplerState s; float4 main(float2 p : TEXCOORD0) : SV_Target { float4 c = 0; [unroll] for (int i = 0; i < 3; i++) c += t.SampleLevel(s, p, 0, int2(i, 0)); return c; }"),
        row("`[loop]`, `[branch]`, `[flatten]`, `[fastopt]`, `[forcecase]`, `[call]`, without an effect", D3D11_UP, Pixel, Translated, "",
            "float4 main(float4 t : TEXCOORD0) : SV_Target { [loop] [fastopt] for (int i = 0; i < 3; i++) { [branch] if (t.x > i) t.y++; [flatten] if (t.x < i) t.z++; } [forcecase] switch ((int)t.x) { case 1: t.y = 0; break; default: break; } [call] switch ((int)t.y) { case 1: t.z = 0; break; default: break; } return t; }"),
        row("`precise`, without an effect", D3D11_UP, Pixel, Translated, "",
            "float4 main(float4 t : TEXCOORD0) : SV_Target { precise float a = t.x * t.y; return a; }"),
        row("`precise` position of a vertex shader", D3D11_UP, Vertex, Translated, "",
            "struct V { precise float4 p : SV_Position; }; V main(float4 p : P) { V v; v.p = p; return v; }"),
        row("`[earlydepthstencil]`, dropped", D3D11_UP, Pixel, Translated, "",
            "RWStructuredBuffer<uint> o : register(u1); [earlydepthstencil] float4 main() : SV_Target { o[0] = 1; return 1; }"),
        row("`[RootSignature]` and `[shader(\"pixel\")]`, without an effect", DXC, Pixel, Translated, "",
            "[RootSignature(\"CBV(b0)\")] [shader(\"pixel\")] float4 main() : SV_Target { return 1; }"),
        row("`[WaveSize]`, without an effect", DXC, Compute, Translated, "",
            "RWStructuredBuffer<uint> o; [WaveSize(32)] [numthreads(64, 1, 1)] void main(uint i : SV_GroupIndex) { o[i] = WaveGetLaneCount(); }"),
        row("`[WaveSize]` with a range, without an effect", DXC, Compute, Translated, "",
            "RWStructuredBuffer<uint> o; [WaveSize(4, 64, 32)] [numthreads(64, 1, 1)] void main(uint i : SV_GroupIndex) { o[i] = WaveGetLaneCount(); }"),
        row("`[WaveOpsIncludeHelperLanes]`, dropped", DXC, Pixel, Translated, "",
            "[WaveOpsIncludeHelperLanes] float4 main(float4 t : T) : SV_Target { return WaveActiveSum(t); }"),
    ]),
    ("Functions", &[
        row("Overloads", ALL, Pixel, Translated, "d3d9/sampler_parameters d3d11/overloads modern/overload_out_parameter",
            "float f(float a) { return a; } float f(float2 a) { return a.y; } float4 main(float4 t : TEXCOORD0) : SV_Target { return f(t.x) + f(t.xy); }"),
        row("Prototypes", ALL, Pixel, Translated, "",
            "float f(float a); float4 main(float4 t : TEXCOORD0) : SV_Target { return f(t.x); } float f(float a) { return a; }"),
        row("Overloads that differ only in the precision", D3D11_UP, Pixel, Translated, "",
            "float f(float a) { return 1; } float f(min16float a) { return 2; } float4 main(min16float4 t : TEXCOORD0) : SV_Target { return f(t.x); }"),
        row("`out` and `inout`, also with parts of a variable", ALL, Pixel, Translated, "modern/evaluation_order modern/overload_matrix_swizzle",
            "void f(out float a, inout float b) { a = b; b = 2; } float4 main(float4 t : TEXCOORD0) : SV_Target { f(t.x, t.y); return t; }"),
        row("`in`, `const` and `uniform` parameters", ALL, Pixel, Translated, "",
            "float f(in float a, const float b, uniform float c) { return a + b + c; } float4 main(float4 t : TEXCOORD0) : SV_Target { return f(t.x, t.y, 2); }"),
        row("Arrays as parameters and results", ALL, Pixel, Translated, "",
            "typedef float A[3]; A f(float a[3]) { a[1] = 5; return a; } void g(out float a[3]) { a[0] = a[1] = a[2] = 1; } float4 main() : SV_Target { float b[3]; g(b); return f(b)[1]; }"),
        row("`groupshared` arrays as parameters", DXC, Compute, Translated, "",
            "groupshared uint g[4]; RWStructuredBuffer<uint> o; void f(groupshared uint a[4], uint i) { a[i] = i; }\n[numthreads(4, 1, 1)] void main(uint i : SV_GroupIndex) { f(g, i); GroupMemoryBarrierWithGroupSync(); o[i] = g[3 - i]; }"),
        row("Default arguments", ALL, Pixel, Translated, "modern/calls_in_globals",
            "float f(float a, float b = 2) { return a * b; } float4 main(float4 t : TEXCOORD0) : SV_Target { return f(t.x); }"),
        row("Methods and `this`", D3D11_UP, Pixel, Translated, "compute/struct_functions modern/namespaces_and_methods",
            "struct S { float a; void g() { this.a += 1; } float f() { return a; } }; float4 main() : SV_Target { S s; s.a = 1; s.g(); return s.f(); }"),
        row("Methods outside of the struct", D3D11_UP, Pixel, Translated, "",
            "struct S { float a; float f(); }; float S::f() { return a; } float4 main() : SV_Target { S s; s.a = 1; return s.f(); }"),
        row("`static` methods and fields", D3D11_UP, Pixel, Translated, "",
            "struct S { static const float K = 2; static float f() { return K; } }; float4 main() : SV_Target { return S::f() + S::K; }"),
        row("A `static` method that is called on an object", DXC, Pixel, Translated, "modern/namespaces_and_methods",
            "struct S { float a; static float twice(float x) { return x * 2; } }; float4 main() : SV_Target { S s; s.a = 1; return s.twice(s.a); }"),
        row("Operators of a struct", DXC, Pixel, Translated, "compute/templates",
            "struct S { float a; S operator+(S o) { S r; r.a = a + o.a; return r; } }; float4 main() : SV_Target { S s; s.a = 1; return (s + s).a; }"),
        row("Function templates", DXC, Pixel, Translated, "compute/templates",
            "template<typename T> T twice(T a) { return a * 2; } float4 main() : SV_Target { return twice(1.0) + twice<int>(2); }"),
        row("Namespaces", D3D11_UP, Pixel, Translated, "modern/namespaces_and_methods",
            "namespace A { namespace B { float f() { return 1; } } } namespace A { float g() { return B::f(); } } float4 main() : SV_Target { return A::g() + ::A::B::f(); }"),
        row("`using namespace A;`", DXC, Pixel, Parsed("`using namespace`"), "",
            "namespace A { float f() { return 1; } } using namespace A; float4 main() : SV_Target { return f(); }"),
        row("`using A::f;`", DXC, Pixel, Parsed("`using` of a name"), "",
            "namespace A { float f() { return 1; } } using A::f; float4 main() : SV_Target { return f(); }"),
        row("Textures as parameters", D3D11_UP, Pixel, Translated, "modern/offsets_in_loops",
            "Texture2D t; float4 f(Texture2D a, int3 p) { return a.Load(p); } float4 main(float4 p : SV_Position) : SV_Target { return f(t, (int3)p.xyz); }"),
        row("Samplers and buffers as parameters, resources as local variables", D3D11_UP, Pixel, Translated, "modern/resources_in_structs modern/buffers_with_two_names",
            "Texture2D t; SamplerState s; StructuredBuffer<float4> b; float4 f(SamplerState c, StructuredBuffer<float4> d, float2 p) { Texture2D a = t; return a.Sample(c, p) + d[1]; } float4 main(float2 p : TEXCOORD0) : SV_Target { return f(s, b, p); }"),
        row("Resources as the result of a function and in `out` parameters", D3D11_UP, Pixel, Translated, "modern/resources_in_structs modern/buffers_from_functions",
            "Texture2D t, u; Texture2D f() { return t; } void g(out Texture2D a) { a = u; } float4 main() : SV_Target { Texture2D a; g(a); return f().Load(int3(0, 0, 0)) + a.Load(int3(0, 0, 0)); }"),
        row("`get()[p]` on a resource that a function returns", D3D11_UP, Pixel, Translated, "modern/buffers_from_functions",
            "Texture2D t; Texture2D get() { return t; } float4 main(float4 p : SV_Position) : SV_Target { return get()[(uint2)p.xy]; }"),
        row("Writes to a buffer that a function or `?:` gives, also to a part as in `get()[1].x = 2`", DXC, Compute, Translated, "modern/buffers_from_functions",
            "struct Q { float x; float4 y[2]; }; static const bool K = true; RWStructuredBuffer<Q> a, b; RWStructuredBuffer<Q> get() { return a; }\n[numthreads(1, 1, 1)] void main(uint p : SV_DispatchThreadID) { get()[p] = (Q)1; get()[1].x = 2; (K ? a : b)[2].y[p] = 3; }"),
        row("Local resources that get their value later", D3D11_UP, Pixel, Translated, "modern/resources_in_structs",
            "Texture2D t, u; float4 main() : SV_Target { Texture2D a; a = t; float4 x = a.Load(int3(0, 0, 0)); a = u; return x + a.Load(int3(0, 0, 0)); }"),
        row("Resource parameters that the function gives another value", D3D11, Pixel, Translated, "d3d11/parameters_with_resources",
            "Texture2D t, u; float4 f(Texture2D a, Texture2D b) { a = b; return a.Load(int3(0, 0, 0)); } float4 main() : SV_Target { return f(t, u); }"),
        row("A resource that `if` or `?:` chooses with a constant or a constant local", D3D11_UP, Pixel, Translated, "modern/buffers_from_functions",
            "static const bool K = true; Texture2D t, u; float4 main() : SV_Target { const int n = 2; Texture2D a = K ? t : u; if (n > 1) a = u; return a.Load(int3(0, 0, 0)) + (n == 1 ? t : u).Load(int3(0, 0, 0)); }"),
        row("A resource that a constant argument chooses", D3D11_UP, Pixel, Parsed("is not the same resource on every path"), "",
            "Texture2D t, u; float4 f(bool first) { Texture2D a = first ? t : u; return a.Load(int3(0, 0, 0)); } float4 main() : SV_Target { return f(true); }"),
        row("Local arrays of resources", D3D11_UP, Pixel, Translated, "modern/resources_in_structs",
            "Texture2D t, u; float4 main() : SV_Target { Texture2D a[2] = { t, u }; a[0] = u; return a[0].Load(int3(0, 0, 0)) + a[1].Load(int3(0, 0, 0)); }"),
        row("`static const` names for a resource", D3D11_UP, Pixel, Translated, "modern/resources_in_structs",
            "Texture2D t; static const Texture2D a = t; float4 main() : SV_Target { return a.Load(int3(0, 0, 0)); }"),
        row("`static` local resources", D3D11, Pixel, Parsed("a `static` local with a resource"), "",
            "Texture2D t; float4 main() : SV_Target { static Texture2D a = t; return a.Load(int3(0, 0, 0)); }"),
        row("Local resources that change in a loop", D3D11_UP, Pixel, Parsed("in the next pass of a loop"), "",
            "Texture2D t, u; float4 main() : SV_Target { Texture2D a = t; float4 r = 0; [unroll] for (int i = 0; i < 2; i++) { r += a.Load(int3(i, 0, 0)); a = u; } return r; }"),
        row("`_Static_assert`", DXC, Pixel, Translated, "",
            "static const int N = 2; _Static_assert(N == 2, \"N is 2\"); float4 main() : SV_Target { return N; }"),
        row("`extern`, `shared`, `volatile`, `inline` and `export`, without an effect", D3D11_UP, Pixel, Translated, "",
            "extern float a; shared float b; inline float f() { return a; } export float g() { return b; } float4 main() : SV_Target { volatile float c = g(); return c + f(); }"),
        row("A function that shares its name with an intrinsic, as in FXC", FXC, Pixel, Translated, "",
            "struct Q { float4 v; }; Q mul(Q a, Q b) { a.v *= b.v; return a; } float4 main(float4 t : TEXCOORD0) : SV_Target { Q q; q.v = t; return mul(q, q).v + mul(t, t); }"),
        row("A function that shares its name with an intrinsic, as in DXC", DXC, Pixel, Translated, "",
            "struct Q { float4 v; }; Q mul(Q a, Q b) { a.v *= b.v; return a; } float4 main(float4 t : TEXCOORD0) : SV_Target { Q q; q.v = t; return mul(q, q).v + mul(t, t); }"),
    ]),
    ("Preprocessor", &[
        row("`#define` with parameters and over two lines, `#`, `##`, `#undef`", ALL, Pixel, Translated, "",
            "#define ADD(a, b) ((a) + \\\n    (b))\n#define NAME(n) v##n\n#define TEXT(a) #a\nstring text = TEXT(some text);\nfloat4 main(float4 t : TEXCOORD0) : SV_Target { float4 NAME(1) = t; return ADD(v1, 1); }\n#undef ADD\n"),
        row("`#if`, `#ifdef`, `#ifndef`, `#elif`, `#else`, `defined`", ALL, Pixel, Translated, "",
            "#define A 2\n#if defined(A) && A > 2\n#error no\n#elif A == 2\n#define B 1\n#else\n#error no\n#endif\n#ifndef B\n#error no\n#endif\n#ifdef C\n#error no\n#endif\nfloat4 main() : SV_Target { return B; }"),
        row("`#include` and `#pragma once`", ALL, Pixel, Translated, "",
            "#include \"common.hlsli\"\n#include <common.hlsli>\nfloat4 main() : SV_Target { return ONE; }"),
        row("Variadic macros with `__VA_ARGS__`", DXC, Pixel, Translated, "",
            "#define V(...) float4(__VA_ARGS__)\nfloat4 main() : SV_Target { return V(1, 2, 3, 4); }"),
        row("`#warning`", DXC, Pixel, Translated, "",
            "#warning text\nfloat4 main() : SV_Target { return 1; }"),
        row("`#line`, `__LINE__`, `#pragma warning`", ALL, Pixel, Translated, "",
            "#pragma warning(disable : 3571)\n#line 7 \"other.hlsl\"\nfloat4 main() : SV_Target { return __LINE__; }"),
        row("`#pragma pack_matrix`", ALL, Pixel, Translated, "",
            "#pragma pack_matrix(row_major)\nfloat4x4 m; float4 main(float4 t : TEXCOORD0) : SV_Target { return mul(m, t); }"),
        row("`__HLSL_VERSION`, `__hlsl_dx_compiler`", DXC, Pixel, Translated, "",
            "#if __HLSL_VERSION < 2021 || !defined(__hlsl_dx_compiler)\n#error no\n#endif\nfloat4 main() : SV_Target { return 1; }"),
        row("`__SHADER_TARGET_STAGE`", DXC, Pixel, Translated, "",
            "float4 main() : SV_Target { return __SHADER_TARGET_STAGE; }"),
        row("`__SHADER_TARGET_MAJOR`", DXC, Pixel, Translated, "",
            "float4 main() : SV_Target { return __SHADER_TARGET_MAJOR; }"),
        row("`__SHADER_TARGET_MINOR`", DXC, Pixel, Translated, "",
            "float4 main() : SV_Target { return __SHADER_TARGET_MINOR; }"),
        row("`__SHADER_STAGE_PIXEL`", DXC, Pixel, Translated, "",
            "float4 main() : SV_Target { return __SHADER_STAGE_PIXEL; }"),
    ]),
    ("Uniforms and constant buffers", &[
        row("Global uniforms", ALL, Pixel, Translated, "d3d9/arithmetic modern/smoothstep_edges",
            "float4 a; float b[3]; float4 main() : SV_Target { return a * b[1]; }"),
        row("`static` and `static const` globals", ALL, Pixel, Translated, "modern/calls_in_globals modern/statics d3d11/statics",
            "static const float K = 2; static float s = K * 3; float4 main() : SV_Target { s += 1; return s; }"),
        row("A write to a uniform", D3D9, Pixel, Translated, "d3d9/written_global",
            "float4 q; float4 main() : COLOR0 { q.x += 1; return q; }"),
        row("`cbuffer` with the layout of Direct3D 10", D3D11_UP, Pixel, Translated, "modern/constant_buffer_layout",
            "cbuffer C { float a; float3 b; float2 c; float d[2]; float e; }; float4 main() : SV_Target { return a + b.z + c.y + d[1] + e; }"),
        row("Structs, arrays, matrices and bools in a `cbuffer`", D3D11_UP, Pixel, Translated, "modern/cbuffer_matrices modern/uniform_struct_alignment modern/uniform_bool_matrix",
            "struct S { float3 a; bool b; }; cbuffer C { S s[2]; float2x3 m; bool2 f; }; float4 main() : SV_Target { return s[1].b ? m[1].xyzz : f.x; }"),
        row("`ConstantBuffer<T>`", DXC, Pixel, Translated, "",
            "struct S { float4 a; }; ConstantBuffer<S> c : register(b2); float4 main() : SV_Target { return c.a; }"),
        row("`ConstantBuffer<T>` as a parameter or a local variable", DXC, Pixel, Translated, "",
            "struct S { float4 a; }; ConstantBuffer<S> c; float4 f(ConstantBuffer<S> p) { ConstantBuffer<S> l = p; return l.a; } float4 main() : SV_Target { return f(c); }"),
        row("Arrays of `ConstantBuffer<T>`", DXC, Pixel, Parsed("arrays of constant buffers"), "",
            "struct S { float4 a; }; ConstantBuffer<S> c[2]; float4 main() : SV_Target { return c[1].a; }"),
        row("`tbuffer`", D3D11_UP, Pixel, Translated, "",
            "tbuffer T : register(t1) { float4 a; }; float4 main() : SV_Target { return a; }"),
        row("`TextureBuffer<T>`", DXC, Pixel, Translated, "",
            "struct S { float4 a; }; TextureBuffer<S> c; float4 main() : SV_Target { return c.a; }"),
        row("`TextureBuffer<T>` as a parameter or a local variable", DXC, Pixel, Translated, "",
            "struct S { float4 a; }; TextureBuffer<S> c; float4 f(TextureBuffer<S> p) { TextureBuffer<S> l = p; return l.a; } float4 main() : SV_Target { return f(c); }"),
        row("`row_major` and `column_major`", ALL, Pixel, Translated, "d3d9/matrix_layout modern/cbuffer_matrices",
            "row_major float2x3 a; column_major float2x3 b; float4 main(float4 t : TEXCOORD0) : SV_Target { return mul(a, t.xyz).xyxy + mul(b, t.xyz).xyxy; }"),
        row("`packoffset`", D3D11_UP, Pixel, Translated, "modern/cbuffer_matrices",
            "cbuffer C { float a : packoffset(c1.y); float2 b : packoffset(c0.z); }; float4 main() : SV_Target { return a + b.x; }"),
        row("16-bit values in buffers", DXC, Pixel, Parsed("16-bit and 64-bit values in buffers"), "",
            "cbuffer C { float16_t2 a; float b; }; float4 main() : SV_Target { return a.x; }"),
        row("64-bit values in buffers", D3D11_UP, Pixel, Parsed("16-bit and 64-bit values in buffers"), "",
            "cbuffer C { double a; float b; }; float4 main() : SV_Target { return (float)a; }"),
        row("Initial values, in the reflection only", D3D11_UP, Pixel, Translated, "",
            "float a = 3; float4 main() : SV_Target { return a; }"),
    ]),
    ("Registers and annotations", &[
        row("`register` for `b`, `t`, `s` and `u`", D3D11_UP, Pixel, Translated, "",
            "cbuffer C : register(b1) { float2 p; }; Texture2D t : register(t3); SamplerState s : register(s2); RWStructuredBuffer<float> o : register(u4); float4 main() : SV_Target { o[0] = 1; return t.Sample(s, p); }"),
        row("`register` for `c` and `s`, also with a profile", D3D9, Pixel, Translated, "",
            "float4 a : register(c3); sampler2D s : register(ps, s1); float4 main(float2 t : TEXCOORD0) : COLOR0 { return tex2D(s, t) * a; }"),
        row("Register spaces", DXC, Pixel, Translated, "",
            "Texture2D a : register(t0, space1); Texture2D b : register(t0, space2); float4 main() : SV_Target { return a[uint2(0, 0)] + b[uint2(0, 0)]; }"),
        row("`[[vk::binding]]`", DXC, Pixel, Translated, "",
            "[[vk::binding(3, 1)]] Texture2D a; float4 main() : SV_Target { return a[uint2(0, 0)]; }"),
        row("`[[vk::image_format]]`", DXC, Compute, Translated, "",
            "[[vk::image_format(\"rgba8\")]] RWTexture2D<float4> o; [numthreads(1, 1, 1)] void main() { o[uint2(0, 0)] = 1; }"),
        row("`[[vk::location]]`, `[[vk::push_constant]]`, without an effect", DXC, Pixel, Translated, "",
            "struct S { float4 a; }; [[vk::push_constant]] S s; float4 main([[vk::location(5)]] float4 a : A) : SV_Target { return s.a + a; }"),
        row("`[[vk::constant_id]]`, as a uniform", DXC, Pixel, Translated, "",
            "[[vk::constant_id(1)]] const int k = 3; float4 main() : SV_Target { return k; }"),
    ]),
    ("Samplers of Direct3D 9", &[
        row("`tex2D`", FXC, Pixel, Translated, "d3d9/texture_filter",
            "sampler2D s; float4 main(float4 t : TEXCOORD0) : SV_Target { return tex2D(s, t.xy); }"),
        row("`tex1D`, `tex3D`, `texCUBE`", FXC, Pixel, Translated, "",
            "sampler1D a; sampler3D c; samplerCUBE d; float4 main(float4 t : TEXCOORD0) : SV_Target { return tex1D(a, t.x) + tex3D(c, t.xyz) + texCUBE(d, t.xyz); }"),
        row("`tex2Dlod`, `tex3Dlod`, `texCUBElod`", FXC, Pixel, Translated, "d3d9/texture_levels d3d9/texture_shapes",
            "sampler2D b; sampler3D c; samplerCUBE d; float4 main(float4 t : TEXCOORD0) : SV_Target { return tex2Dlod(b, t) + tex3Dlod(c, t) + texCUBElod(d, t); }"),
        row("`tex2Dbias`, `tex2Dproj`", FXC, Pixel, Translated, "d3d9/texture_projection",
            "sampler2D s; float4 main(float4 t : TEXCOORD0) : SV_Target { return tex2Dbias(s, t) + tex2Dproj(s, t); }"),
        row("`tex2Dgrad`", FXC, Pixel, Translated, "",
            "sampler2D s; float4 main(float4 t : TEXCOORD0) : SV_Target { return tex2Dgrad(s, t.xy, t.xy, 1); }"),
        row("`tex1Dlod`, and `bias`, `grad`, `proj` for 1D, 3D and cube textures", FXC, Pixel, Translated, "",
            "sampler1D a; sampler3D c; samplerCUBE d; float4 main(float4 t : TEXCOORD0) : SV_Target { return tex1Dlod(a, t) + tex1Dbias(a, t) + tex3Dbias(c, t) + texCUBEbias(d, t) + tex1Dgrad(a, t.x, 1, 1) + tex3Dgrad(c, t.xyz, 1, 1) + texCUBEgrad(d, t.xyz, 1, 1) + tex1Dproj(a, t) + tex3Dproj(c, t) + texCUBEproj(d, t); }"),
        row("`tex2D` with gradients as 4 arguments", FXC, Pixel, Translated, "",
            "sampler2D s; float4 main(float4 t : TEXCOORD0) : SV_Target { return tex2D(s, t.xy, t.zw, t.yx); }"),
        row("`tex2Dlod` in a vertex shader", D3D9, Vertex, Translated, "",
            "sampler2D s; float4 main(float4 p : POSITION) : POSITION { return p + tex2Dlod(s, p); }"),
        row("`sampler` without a shape", FXC, Pixel, Translated, "d3d9/sampler_parameters",
            "sampler s; float4 main(float4 t : TEXCOORD0) : SV_Target { return tex2D(s, t.xy); }"),
        row("Samplers as parameters and local variables", FXC, Pixel, Translated, "d3d9/sampler_parameters",
            "sampler2D s; float4 f(sampler2D a, float2 p) { return tex2D(a, p); } float4 main(float4 t : TEXCOORD0) : SV_Target { sampler2D c = s; return f(c, t.xy); }"),
        row("Arrays of samplers", FXC, Pixel, Translated, "",
            "sampler2D s[2]; float4 main(float4 t : TEXCOORD0) : SV_Target { return tex2D(s[0], t.xy) + tex2D(s[1], t.zw); }"),
        row("`texture` and `sampler_state`, without the states", FXC, Pixel, Translated, "",
            "texture t; sampler2D s = sampler_state { Texture = <t>; MinFilter = Linear; AddressU = Clamp; }; float4 main(float4 p : TEXCOORD0) : SV_Target { return tex2D(s, p.xy); }"),
    ]),
    ("Textures", &[
        row("`Texture1D`, `Texture2D`, `Texture3D`, `TextureCube`", D3D11_UP, Pixel, Translated, "modern/texture_objects modern/texture_methods",
            "Texture1D a; Texture2D b; Texture3D c; TextureCube d; SamplerState s; float4 main(float3 p : P) : SV_Target { return a.Sample(s, p.x) + b.Sample(s, p.xy) + c.Sample(s, p) + d.Sample(s, p); }"),
        row("`Texture2DArray`", D3D11_UP, Pixel, Translated, "modern/texture_methods compute/texture_reads",
            "Texture2DArray a; SamplerState s; float4 main(float3 p : P) : SV_Target { return a.Sample(s, p); }"),
        row("`Texture1DArray`, `TextureCubeArray`", D3D11_UP, Pixel, Translated, "",
            "Texture1DArray a; TextureCubeArray b; SamplerState s; float4 main(float4 p : P) : SV_Target { return a.Sample(s, p.xy) + b.Sample(s, p); }"),
        row("`Texture2DMSArray`", D3D11_UP, Pixel, NoEquivalent("Texture2DMSArray"), "",
            "Texture2DMSArray<float4> a; float4 main() : SV_Target { return a.Load(int3(0, 0, 0), 0); }"),
        row("Textures of integers", D3D11_UP, Pixel, Translated, "modern/texture_objects",
            "Texture2D<uint2> a; float4 main() : SV_Target { return a.Load(int3(0, 0, 0)).xyxy; }"),
        row("`Sample`", D3D11_UP, Pixel, Translated, "modern/texture_objects modern/texture_methods",
            "Texture2D t; SamplerState s; float4 main(float2 p : P) : SV_Target { return t.Sample(s, p); }"),
        row("`SampleBias`", D3D11_UP, Pixel, Translated, "modern/texture_bias",
            "Texture2D t; SamplerState s; float4 main(float2 p : P) : SV_Target { return t.SampleBias(s, p, 1); }"),
        row("`SampleLevel`, in every stage", D3D11_UP, Compute, Translated, "compute/texture_reads modern/texture_objects",
            "Texture2D t; SamplerState s; RWStructuredBuffer<float4> o; [numthreads(1, 1, 1)] void main() { o[0] = t.SampleLevel(s, 0.5, 0); }"),
        row("`SampleGrad`", D3D11_UP, Pixel, Translated, "modern/texture_methods",
            "Texture2D t; SamplerState s; float4 main(float2 p : P) : SV_Target { return t.SampleGrad(s, p, 0.1, 0.1); }"),
        row("`SampleCmp`", D3D11_UP, Pixel, Translated, "",
            "Texture2D<float> t; SamplerComparisonState s; float4 main(float2 p : P) : SV_Target { return t.SampleCmp(s, p, 0.5); }"),
        row("`SampleCmpLevelZero`", D3D11_UP, Pixel, Translated, "modern/texture_objects modern/texture_methods",
            "Texture2D<float> t; SamplerComparisonState s; float4 main(float2 p : P) : SV_Target { return t.SampleCmpLevelZero(s, p, 0.5); }"),
        row("`SampleCmp`, `SampleCmpLevelZero` and `GatherCmp` on arrays and cubes", D3D11_UP, Pixel, Translated, "",
            "Texture2DArray<float> a; TextureCube<float> b; TextureCubeArray<float> c; SamplerComparisonState s; float4 main(float4 p : P) : SV_Target { return a.SampleCmp(s, p.xyz, 0.5) + b.SampleCmp(s, p.xyz, 0.5) + c.SampleCmpLevelZero(s, p, 0.5) + a.GatherCmp(s, p.xyz, 0.5) + b.GatherCmp(s, p.xyz, 0.5); }"),
        row("`SampleCmp` on a `Texture1D`", D3D11_UP, Pixel, NoEquivalent("1D texture"), "",
            "Texture1D<float> t; SamplerComparisonState s; float4 main(float2 p : P) : SV_Target { return t.SampleCmp(s, p.x, 0.5); }"),
        row("`Sample` in a compute shader", DXC, Compute, NoEquivalent("only in a pixel shader"), "",
            "Texture2D t; SamplerState s; RWStructuredBuffer<float4> o; [numthreads(8, 8, 1)] void main(uint3 i : SV_DispatchThreadID) { o[i.x] = t.Sample(s, i.xy / 8.0); }"),
        row("`SampleCmpLevel`", DXC, Pixel, NoEquivalent("SampleCmpLevel"), "",
            "Texture2D<float> t; SamplerComparisonState s; float4 main(float2 p : P) : SV_Target { return t.SampleCmpLevel(s, p, 0.5, 1); }"),
        row("`SampleCmpBias`", DXC, Pixel, NoEquivalent("SampleCmpBias"), "",
            "Texture2D<float> t; SamplerComparisonState s; float4 main(float2 p : P) : SV_Target { return t.SampleCmpBias(s, p, 0.5, 1); }"),
        row("`SampleCmpGrad`", DXC, Pixel, NoEquivalent("SampleCmpGrad"), "",
            "Texture2D<float> t; SamplerComparisonState s; float4 main(float2 p : P) : SV_Target { return t.SampleCmpGrad(s, p, 0.5, 1, 1); }"),
        row("Constant offsets", D3D11_UP, Pixel, Translated, "modern/texture_methods modern/offsets_in_loops",
            "Texture2D t; SamplerState s; float4 main(float2 p : P) : SV_Target { return t.Sample(s, p, int2(1, -2)); }"),
        row("The LOD clamp and the status of a texture access", D3D11_UP, Pixel, NoEquivalent("LOD clamp"), "",
            "Texture2D t; SamplerState s; float4 main(float2 p : P) : SV_Target { uint u; return t.Sample(s, p, int2(0, 0), 1.0, u); }"),
        row("`Gather`, `GatherRed`, `GatherGreen`, `GatherBlue`, `GatherAlpha`", D3D11_UP, Pixel, Translated, "modern/texture_methods",
            "Texture2D t; SamplerState s; float4 main(float2 p : P) : SV_Target { return t.Gather(s, p) + t.GatherRed(s, p) + t.GatherGreen(s, p) + t.GatherBlue(s, p) + t.GatherAlpha(s, p); }"),
        row("`Gather` on arrays and cubes", D3D11_UP, Pixel, Translated, "",
            "Texture2DArray a; TextureCube b; TextureCubeArray c; SamplerState s; float4 main(float4 p : P) : SV_Target { return a.Gather(s, p.xyz) + b.Gather(s, p.xyz) + c.GatherBlue(s, p); }"),
        row("`Gather` with an offset or four offsets", D3D11_UP, Pixel, Translated, "modern/texture_methods",
            "Texture2D t; SamplerState s; float4 main(float2 p : P) : SV_Target { return t.GatherRed(s, p, int2(1, 0)) + t.GatherGreen(s, p, int2(1, 0), int2(0, 1), int2(-1, 0), int2(0, -1)); }"),
        row("`GatherCmp`, `GatherCmpRed`", D3D11_UP, Pixel, Translated, "modern/texture_methods",
            "Texture2D<float> t; SamplerComparisonState s; float4 main(float2 p : P) : SV_Target { return t.GatherCmp(s, p, 0.5) + t.GatherCmpRed(s, p, 0.5); }"),
        row("`GatherRaw`", DXC, Pixel, NoEquivalent("GatherRaw"), "",
            "Texture2D<uint> t; SamplerState s; float4 main(float2 p : P) : SV_Target { return t.GatherRaw(s, p); }"),
        row("`Load` with a level and an offset", D3D11_UP, Pixel, Translated, "modern/texture_methods",
            "Texture2D t; float4 main(float4 p : SV_Position) : SV_Target { return t.Load(int3(p.xy, 1), int2(2, -3)); }"),
        row("`Load` with a computed offset", DXC, Pixel, Translated, "",
            "Texture2D t; float4 main(float4 p : SV_Position) : SV_Target { return t.Load(int3(p.xy, 1), int2(p.xy)); }"),
        row("`Texture2DMS`: `Load` and `t.sample[i][p]`", D3D11_UP, Pixel, Translated, "",
            "Texture2DMS<float4> t; float4 main(float4 p : SV_Position) : SV_Target { return t.Load((int2)p.xy, 3, int2(1, 0)) + t.sample[1][(uint2)p.xy]; }"),
        row("`t[p]` and `t.mips[1][p]`", D3D11_UP, Pixel, Translated, "modern/texture_methods",
            "Texture2D t; float4 main(float4 p : SV_Position) : SV_Target { return t[(uint2)p.xy] + t.mips[1][(uint2)p.xy]; }"),
        row("`GetDimensions`, also with floats", D3D11_UP, Pixel, Translated, "modern/texture_methods",
            "Texture2D t; float4 main() : SV_Target { uint w, h, n; t.GetDimensions(1, w, h, n); float x, y; t.GetDimensions(x, y); return float4(w + x, h + y, n, 1); }"),
        row("`GetDimensions` of a `Texture2DMS`", D3D11_UP, Pixel, Translated, "",
            "Texture2DMS<int2> t; float4 main() : SV_Target { uint w, h, n; t.GetDimensions(w, h, n); return float4(w, h, n, t.Load(int2(0, 0), 1).x); }"),
        row("`GetSamplePosition`", D3D11_UP, Pixel, NoEquivalent("GetSamplePosition"), "",
            "Texture2DMS<float4> t; float4 main() : SV_Target { return t.GetSamplePosition(0).xyxy; }"),
        row("`CalculateLevelOfDetail`", D3D11_UP, Pixel, NoEquivalent("`CalculateLevelOfDetail`"), "",
            "Texture2D t; SamplerState s; float4 main(float2 p : P) : SV_Target { return t.CalculateLevelOfDetail(s, p); }"),
        row("`CalculateLevelOfDetailUnclamped`", D3D11_UP, Pixel, NoEquivalent("`CalculateLevelOfDetailUnclamped`"), "",
            "Texture2D t; SamplerState s; float4 main(float2 p : P) : SV_Target { return t.CalculateLevelOfDetailUnclamped(s, p); }"),
        row("`SamplerState` with states, without their effect", D3D11_UP, Pixel, Translated, "d3d11/effect_file",
            "Texture2D t; SamplerState s { Filter = MIN_MAG_MIP_LINEAR; AddressU = Wrap; }; float4 main(float2 p : P) : SV_Target { return t.Sample(s, p); }"),
        row("`RWTexture2DMS`", DXC, Pixel, NoEquivalent("RWTexture2DMS"), "",
            "RWTexture2DMS<float4> a : register(u1); float4 main() : SV_Target { return a[uint2(0, 0)]; }"),
        row("`FeedbackTexture2D`", DXC, Pixel, NoEquivalent("FeedbackTexture2D"), "",
            "FeedbackTexture2D<SAMPLER_FEEDBACK_MIN_MIP> f : register(u2); Texture2D t; SamplerState s; float4 main(float2 p : P) : SV_Target { f.WriteSamplerFeedback(t, s, p); return 1; }"),
        row("`RWTexture2D`: `[]` and writes", D3D11_UP, Compute, Translated, "compute/image_reads compute/image_formats",
            "RWTexture2D<float> t; RWTexture2D<float4> o; [numthreads(8, 8, 1)] void main(uint3 i : SV_DispatchThreadID) { t[i.xy] += t[i.yx]; o[i.xy] = 1; }"),
        row("`Load` of an `RWTexture2D`", D3D11_UP, Compute, Translated, "",
            "RWTexture2D<float> t; RWTexture2D<float4> o; [numthreads(8, 8, 1)] void main(uint3 i : SV_DispatchThreadID) { o[i.xy] = t.Load((int2)i.yx); }"),
        row("Reads and writes of an `RWTexture2D<float4>`", D3D11_UP, Compute, Translated, "",
            "RWTexture2D<float4> t; [numthreads(8, 8, 1)] void main(uint3 i : SV_DispatchThreadID) { t[i.xy] *= 2; }"),
        row("`RWTexture3D`, `RWTexture2DArray`", D3D11_UP, Compute, Translated, "compute/image_formats",
            "RWTexture3D<uint4> a; RWTexture2DArray<float4> b; [numthreads(1, 1, 1)] void main(uint3 i : SV_DispatchThreadID) { a[i] = 1; b[i] = 2; }"),
        row("`RWTexture1D`, `RWTexture1DArray`", D3D11_UP, Compute, Translated, "",
            "RWTexture1D<float4> a; RWTexture1DArray<int4> b; [numthreads(1, 1, 1)] void main(uint3 i : SV_DispatchThreadID) { a[i.x] = 1; b[i.xy] = 2; }"),
        row("`RWTexture2D<unorm float4>`", D3D11_UP, Compute, Translated, "compute/image_formats",
            "RWTexture2D<unorm float4> t; [numthreads(1, 1, 1)] void main() { t[uint2(0, 0)] = 1; }"),
        row("`RasterizerOrderedTexture2D`", D3D11_UP, Pixel, NoEquivalent("RasterizerOrderedTexture2D"), "",
            "RasterizerOrderedTexture2D<float4> t; float4 main(float4 p : SV_Position) : SV_Target { t[(uint2)p.xy] += 1; return 1; }"),
        row("`RasterizerOrderedStructuredBuffer`", D3D11_UP, Pixel, NoEquivalent("RasterizerOrderedStructuredBuffer"), "",
            "RasterizerOrderedStructuredBuffer<uint> b; float4 main() : SV_Target { b[0] += 1; return 1; }"),
    ]),
    ("Buffers", &[
        row("`Buffer`", D3D11_UP, Compute, Translated, "compute/typed_buffer",
            "Buffer<float> b; RWStructuredBuffer<float> o; [numthreads(1, 1, 1)] void main() { o[0] = b[1] + b.Load(2); }"),
        row("`RWBuffer`", D3D11_UP, Compute, Translated, "compute/typed_buffer",
            "RWBuffer<float> b; [numthreads(1, 1, 1)] void main() { b[0] = b[1] * 2; }"),
        row("`Buffer<unorm float4>`, `RWBuffer<float4>`, with 32 bits for each component", D3D11_UP, Compute, Translated, "",
            "Buffer<unorm float4> b; RWBuffer<float4> o; [numthreads(1, 1, 1)] void main() { o[0] = b[1]; }"),
        row("`StructuredBuffer`", D3D11_UP, Compute, Translated, "compute/structured_struct compute/structured_float",
            "struct S { float3 a; uint b; }; StructuredBuffer<S> b; RWStructuredBuffer<float3> o; [numthreads(1, 1, 1)] void main() { o[0] = b[1].a + b.Load(2).b; }"),
        row("`RWStructuredBuffer`", D3D11_UP, Compute, Translated, "compute/structured_struct compute/buffer_layouts",
            "struct S { float3 a; uint b; }; RWStructuredBuffer<S> b; [numthreads(1, 1, 1)] void main() { S s = b[0]; s.b++; b[1] = s; b[2].a.y *= 2; }"),
        row("Matrices, arrays and structs in a structured buffer", D3D11_UP, Compute, Translated, "compute/structured_matrix compute/buffer_layouts",
            "struct I { float2 a; }; struct S { float3x3 m; I i[2]; row_major float2x3 r; }; RWStructuredBuffer<S> b; [numthreads(1, 1, 1)] void main() { b[0].m[1].x = b[1].i[1].a.y + b[2].r[1].z; }"),
        row("`IncrementCounter`, `DecrementCounter`", D3D11_UP, Compute, Translated, "",
            "RWStructuredBuffer<uint> b; RWStructuredBuffer<uint> c; [numthreads(1, 1, 1)] void main() { b[b.IncrementCounter()] = 1; c[c.DecrementCounter()] = 2; }"),
        row("`AppendStructuredBuffer`, `ConsumeStructuredBuffer`", D3D11_UP, Compute, Translated, "",
            "AppendStructuredBuffer<float4> a; ConsumeStructuredBuffer<float4> c; [numthreads(1, 1, 1)] void main() { a.Append(c.Consume()); }"),
        row("`ByteAddressBuffer`: `Load` to `Load4`", D3D11_UP, Compute, Translated, "compute/byte_address",
            "ByteAddressBuffer b; RWStructuredBuffer<uint4> o; [numthreads(1, 1, 1)] void main() { o[0] = b.Load4(0) + b.Load(4) + b.Load3(8).xyzz; }"),
        row("`RWByteAddressBuffer`: `Store` to `Store4`", D3D11_UP, Compute, Translated, "compute/byte_address",
            "RWByteAddressBuffer b; [numthreads(1, 1, 1)] void main() { b.Store(0, 1); b.Store4(16, uint4(1, 2, 3, 4)); }"),
        row("`Load<T>` and `Store<T>`", DXC, Compute, Translated, "",
            "struct S { float3 a; int b; }; RWByteAddressBuffer b; [numthreads(1, 1, 1)] void main() { S s = b.Load<S>(0); b.Store<S>(16, s); b.Store(32, 1.5); }"),
        row("`GetDimensions` of a buffer", D3D11_UP, Compute, Translated, "",
            "StructuredBuffer<float4> a; ByteAddressBuffer b; RWStructuredBuffer<uint> o; [numthreads(1, 1, 1)] void main() { uint n, s, m; a.GetDimensions(n, s); b.GetDimensions(m); o[0] = n + s + m; }"),
        row("Reads and writes outside of a buffer", D3D11_UP, Compute, Translated, "compute/out_of_bounds",
            "StructuredBuffer<float> a; RWStructuredBuffer<float> o; [numthreads(8, 1, 1)] void main(uint i : SV_GroupIndex) { o[i * 99] = a[i * 99]; }"),
        row("`globallycoherent`, without an effect", D3D11_UP, Compute, Translated, "",
            "globallycoherent RWStructuredBuffer<uint> b; [numthreads(1, 1, 1)] void main() { b[0] = 1; }"),
        row("Writable buffers in a pixel shader", D3D11_UP, Pixel, Translated, "",
            "RWStructuredBuffer<uint> b : register(u1); float4 main() : SV_Target { b[0] = 1; return 1; }"),
        row("Textures and buffers in a vertex shader", D3D11_UP, Vertex, Translated, "vertex/vertex_textures vertex/vertex_ids",
            "Texture2D t; SamplerState s; StructuredBuffer<float4> a; Buffer<float4> b; float4 main(float4 p : P) : SV_Position { return p + t.SampleLevel(s, p.xy, 0) + t.Load(int3(0, 0, 0)) + a[1] + b[2]; }"),
        row("Writable buffers in a vertex shader", D3D11_UP, Vertex, NoEquivalent("vertex shader"), "",
            "RWStructuredBuffer<uint> b : register(u1); float4 main(float4 p : P) : SV_Position { b[0] = 1; return p; }"),
        row("Arrays of resources", D3D11_UP, Pixel, Translated, "",
            "Texture2D t[3]; SamplerState s[2]; float4 main(float2 p : P) : SV_Target { return t[1].Sample(s[0], p) + t[2].Sample(s[1], p); }"),
        row("Arrays of arrays of resources", D3D11_UP, Pixel, Parsed("nested arrays of resources"), "",
            "Texture2D t[2][2]; float4 main() : SV_Target { return t[1][0][uint2(0, 0)]; }"),
        row("Computed indexes of resources and `NonUniformResourceIndex`", DXC, Pixel, Translated, "",
            "Texture2D t[3]; uint k; float4 main(nointerpolation uint i : I) : SV_Target { return t[k][uint2(0, 0)] + t[NonUniformResourceIndex(i)][uint2(0, 0)]; }"),
        row("Index of a resource array from a function", DXC, Pixel, Translated, "",
            "Texture2D t[3]; uint k; Texture2D get(uint i) { return t[i % 3]; } float4 main() : SV_Target { return get(k).Load(int3(0, 0, 0)); }"),
        row("The same, with a variable that gets a second value", DXC, Pixel, Parsed("or its index is not known here"), "",
            "Texture2D t[3]; uint k; Texture2D get(uint i) { i++; return t[i % 3]; } float4 main() : SV_Target { return get(k).Load(int3(0, 0, 0)); }"),
        row("Arrays of resources without a size", DXC, Pixel, NoEquivalent("without a size"), "",
            "Texture2D t[]; uint i; float4 main() : SV_Target { return t[i][uint2(0, 0)]; }"),
        row("`ResourceDescriptorHeap`", DXC, Pixel, NoEquivalent("ResourceDescriptorHeap"), "",
            "uint i; float4 main() : SV_Target { Texture2D t = ResourceDescriptorHeap[i]; return t[uint2(0, 0)]; }"),
        row("`SamplerDescriptorHeap`", DXC, Pixel, NoEquivalent("SamplerDescriptorHeap"), "",
            "uint i; Texture2D t; float4 main() : SV_Target { SamplerState s = SamplerDescriptorHeap[i]; return t.Sample(s, 0.5); }"),
    ]),
    ("Compute", &[
        row("`[numthreads]`, also with constants", D3D11_UP, Compute, Translated, "compute/thread_ids compute/groupshared_sum",
            "#define N 8\nstatic const int M = 2; RWStructuredBuffer<uint> o; [numthreads(N, M, 1)] void main(uint i : SV_GroupIndex) { o[i] = i; }"),
        row("`groupshared` scalars and arrays", D3D11_UP, Compute, Translated, "compute/groupshared_sum compute/atomic_signed",
            "groupshared uint g[4]; groupshared uint n; RWStructuredBuffer<uint> o; [numthreads(4, 1, 1)] void main(uint i : SV_GroupIndex) { g[i] = i; if (i == 0) n = 3; GroupMemoryBarrierWithGroupSync(); o[i] = g[3 - i] + n; }"),
        row("`groupshared` structs", D3D11_UP, Compute, Translated, "",
            "struct S { float a; float3 b; }; groupshared S g[4]; RWStructuredBuffer<float> o; [numthreads(4, 1, 1)] void main(uint i : SV_GroupIndex) { g[i].b.y = i; GroupMemoryBarrierWithGroupSync(); o[i] = g[3 - i].b.y; }"),
        row("`GroupMemoryBarrierWithGroupSync`", D3D11_UP, Compute, Translated, "compute/groupshared_sum compute/atomic_signed compute/barrier_in_loop",
            "[numthreads(4, 1, 1)] void main() { GroupMemoryBarrierWithGroupSync(); }"),
        row("`DeviceMemoryBarrierWithGroupSync`, `AllMemoryBarrierWithGroupSync`", D3D11_UP, Compute, Translated, "",
            "[numthreads(4, 1, 1)] void main() { DeviceMemoryBarrierWithGroupSync(); AllMemoryBarrierWithGroupSync(); }"),
        row("`GroupMemoryBarrier`, `DeviceMemoryBarrier`, `AllMemoryBarrier`", D3D11_UP, Compute, Translated, "",
            "[numthreads(4, 1, 1)] void main() { GroupMemoryBarrier(); DeviceMemoryBarrier(); AllMemoryBarrier(); }"),
        row("`Barrier`", DXC, Compute, Parsed("UAV_MEMORY"), "",
            "RWStructuredBuffer<uint> o; [numthreads(4, 1, 1)] void main() { o[0] = 1; Barrier(UAV_MEMORY, GROUP_SYNC | GROUP_SCOPE); }"),
        row("`InterlockedAdd`, `And`, `Or`, `Xor`, `Min`, `Max`", D3D11_UP, Compute, Translated, "compute/atomics compute/atomic_signed",
            "groupshared int g; RWStructuredBuffer<uint> o; [numthreads(4, 1, 1)] void main(uint i : SV_GroupIndex) { if (i == 0) g = 0; GroupMemoryBarrierWithGroupSync(); int a; InterlockedAdd(g, 1); InterlockedMin(g, -2, a); InterlockedMax(g, 3); InterlockedXor(o[0], 1); InterlockedAnd(o[0], 7); InterlockedOr(o[0], 8); o[1 + i] = a; }"),
        row("Atomics on members of structs", D3D11_UP, Compute, Translated, "",
            "struct S { uint n; uint k[2]; }; RWStructuredBuffer<S> b; groupshared S g; [numthreads(4, 1, 1)] void main() { InterlockedAdd(b[0].k[1], 1); InterlockedMax(g.n, 2); }"),
        row("`InterlockedCompareExchange`", D3D11_UP, Compute, Translated, "compute/atomics",
            "RWStructuredBuffer<uint> o; [numthreads(4, 1, 1)] void main(uint i : SV_GroupIndex) { uint a; InterlockedCompareExchange(o[0], 1, 2, a); o[1 + i] = a; }"),
        row("`InterlockedExchange`, `InterlockedCompareStore`, atomics on an `RWBuffer`", D3D11_UP, Compute, Translated, "",
            "RWBuffer<uint> o; [numthreads(4, 1, 1)] void main() { uint a; InterlockedExchange(o[0], 7, a); InterlockedCompareStore(o[1], a, 3); }"),
        row("Atomic exchanges of floats", DXC, Compute, Translated, "",
            "RWStructuredBuffer<float> o; [numthreads(4, 1, 1)] void main() { float a; InterlockedExchange(o[0], 1.5, a); InterlockedCompareExchangeFloatBitwise(o[1], a, 2.5, a); InterlockedCompareStoreFloatBitwise(o[2], a, 3); }"),
        row("Atomic methods of `RWByteAddressBuffer`", D3D11_UP, Compute, Translated, "compute/atomics",
            "RWByteAddressBuffer b; [numthreads(4, 1, 1)] void main() { uint a; b.InterlockedAdd(4, 1, a); b.InterlockedCompareExchange(8, a, 2, a); }"),
        row("Signed `InterlockedMin` on an `RWByteAddressBuffer`", D3D11_UP, Compute, Parsed("InterlockedMin"), "",
            "RWByteAddressBuffer b; [numthreads(4, 1, 1)] void main() { int a = -1; b.InterlockedMin(4, a); }"),
        row("Signed `InterlockedMax` on an `RWByteAddressBuffer`", D3D11_UP, Compute, Parsed("InterlockedMax"), "",
            "RWByteAddressBuffer b; [numthreads(4, 1, 1)] void main() { int a = -1; b.InterlockedMax(4, a); }"),
        row("Atomics on textures", D3D11_UP, Compute, NoEquivalent("atomic operations on textures"), "",
            "RWTexture2D<uint> t; [numthreads(4, 1, 1)] void main() { InterlockedAdd(t[uint2(0, 0)], 1); }"),
        row("64-bit atomics", DXC, Compute, NoEquivalent("InterlockedAdd64"), "",
            "RWByteAddressBuffer b; [numthreads(4, 1, 1)] void main() { b.InterlockedAdd64(8, 1); }"),
    ]),
    ("Intrinsics", &[
        row("`abs`, `sign`, `min`, `max`, `clamp`, `saturate`", ALL, Pixel, Translated, "modern/clamps modern/rounding d3d9/blending",
            "float4 main(float4 t : TEXCOORD0) : SV_Target { return abs(t) + sign(t) + min(t, 1) + max(t, 2) + clamp(t, 0, 3) + saturate(t); }"),
        row("`floor`, `ceil`, `round`, `trunc`, `frac`, `fmod`", ALL, Pixel, Translated, "modern/rounding modern/modulo d3d9/rounding d3d9/round_half",
            "float4 main(float4 t : TEXCOORD0) : SV_Target { return floor(t) + ceil(t) + round(t) + trunc(t) + frac(t) + fmod(t, 3); }"),
        row("`pow`, `exp`, `exp2`, `log`, `log2`, `log10`", ALL, Pixel, Translated, "modern/exponentials d3d9/abs_domain d3d9/pow_of_constants",
            "float4 main(float4 t : TEXCOORD0) : SV_Target { return pow(t, t.yxwz) + exp(t) + exp2(t) + log(t) + log2(t) + log10(t); }"),
        row("`sqrt`, `rsqrt`, `rcp`", ALL, Pixel, Translated, "modern/exponentials d3d9/abs_domain",
            "float4 main(float4 t : TEXCOORD0) : SV_Target { return sqrt(t) + rsqrt(t) + rcp(t); }"),
        row("`sin`, `cos`, `tan`, `sincos`, `asin`, `acos`, `atan`, `atan2`, `sinh`, `cosh`, `tanh`", ALL, Pixel, Translated, "modern/trigonometry d3d9/trigonometry d3d9/inverse_trigonometry",
            "float4 main(float4 t : TEXCOORD0) : SV_Target { float s, c; sincos(t.x, s, c); return s + c + tan(t) + asin(t) + acos(t) + atan(t) + atan2(t, 2) + sinh(t) + cosh(t) + tanh(t); }"),
        row("`degrees`, `radians`, `ldexp`, `dst`, `D3DCOLORtoUBYTE4`", ALL, Pixel, Translated, "",
            "float4 main(float4 t : TEXCOORD0) : SV_Target { return degrees(t) + radians(t) + ldexp(t, 2) + dst(t, t) + D3DCOLORtoUBYTE4(t); }"),
        row("`lerp`, `step`, `smoothstep`", ALL, Pixel, Translated, "modern/smoothstep_edges modern/pow_and_lerp_special_values d3d9/blending",
            "float4 main(float4 t : TEXCOORD0) : SV_Target { return lerp(t, 1, 0.5) + step(t, 1) + smoothstep(0, 1, t); }"),
        row("`dot`, `cross`, `length`, `distance`, `normalize`", ALL, Pixel, Translated, "modern/vectors d3d9/vectors modern/geometry_forms",
            "float4 main(float4 t : TEXCOORD0) : SV_Target { return dot(t, t) + length(t) + distance(t, 1) + normalize(t) + cross(t.xyz, t.yzx).xyzz; }"),
        row("`reflect`, `refract`, `faceforward`", ALL, Pixel, Translated, "modern/vectors modern/geometry_forms",
            "float4 main(float3 t : TEXCOORD0) : SV_Target { return (reflect(t, t.yzx) + refract(t, t.yzx, 0.5) + faceforward(t, t, t)).xyzz; }"),
        row("`mul`, `transpose`, `determinant`", ALL, Pixel, Translated, "modern/matrices d3d9/matrices",
            "float3x3 m; float4 main(float3 t : TEXCOORD0) : SV_Target { return mul(mul(m, transpose(m)), t).xyzz + mul(t, m).x + determinant(m); }"),
        row("`all`, `any`", ALL, Pixel, Translated, "modern/any_all",
            "float4 main(float4 t : TEXCOORD0) : SV_Target { return all(t > 0) + any(t); }"),
        row("`isnan`, `isinf`, `isfinite`", ALL, Pixel, Translated, "modern/float_classes d3d9/float_classes",
            "float4 main(float4 t : TEXCOORD0) : SV_Target { return isnan(t) + isinf(t) + isfinite(t); }"),
        row("`isnormal`", DXC, Pixel, Translated, "modern/float_is_normal",
            "float4 main(float4 t : TEXCOORD0) : SV_Target { return isnormal(t); }"),
        row("`modf`, `frexp`", ALL, Pixel, Translated, "modern/modulo modern/matrix_intrinsics",
            "float4 main(float4 t : TEXCOORD0) : SV_Target { float a, b; return modf(t.x, a) + frexp(t.y, b) + a + b; }"),
        row("`mad`, `lit`", ALL, Pixel, Translated, "modern/vectors modern/geometry_forms",
            "float4 main(float4 t : TEXCOORD0) : SV_Target { return mad(t, t, 1) + lit(t.x, t.y, 2); }"),
        row("`fma`, as one operation or two", D3D11_UP, Pixel, Translated, "",
            "float4 main(float4 t : TEXCOORD0) : SV_Target { return (float)fma((double)t.x, (double)t.y, (double)t.z); }"),
        row("`asfloat`, `asint`, `asuint`", D3D11_UP, Pixel, Translated, "modern/bit_casts modern/nan_bits",
            "float4 main(float4 t : TEXCOORD0) : SV_Target { return asfloat(asuint(t) ^ 1) + asint(t.x); }"),
        row("`asfloat16`, `asint16`, `asuint16`", DXC, Pixel, Translated, "modern/half_bits",
            "float4 main(float4 t : TEXCOORD0) : SV_Target { return asuint16((float16_t)t.x) + asint16((float16_t)t.y) + asfloat16((uint16_t)3); }"),
        row("`asdouble`", D3D11_UP, Pixel, NoEquivalent("asdouble"), "",
            "float4 main() : SV_Target { return (float)asdouble(1u, 2u); }"),
        row("`asuint` with three arguments", D3D11_UP, Pixel, NoEquivalent("with three arguments"), "",
            "float4 main(float4 t : TEXCOORD0) : SV_Target { uint a, b; asuint((double)t.x, a, b); return a + b; }"),
        row("`f16tof32`, `f32tof16`", D3D11_UP, Pixel, Translated, "modern/half_floats compute/float_to_int",
            "float4 main(float4 t : TEXCOORD0) : SV_Target { return f16tof32(f32tof16(t)); }"),
        row("`countbits`, `reversebits`, `firstbithigh`, `firstbitlow`", D3D11_UP, Pixel, Translated, "modern/bit_functions modern/bit_intrinsics",
            "float4 main(nointerpolation uint4 t : T) : SV_Target { return countbits(t) + reversebits(t) + firstbithigh(t) + firstbitlow(t); }"),
        row("`dot4add_u8packed`, `dot4add_i8packed`", DXC, Pixel, Translated, "modern/packed_dot_products",
            "float4 main(nointerpolation uint4 t : T) : SV_Target { return dot4add_u8packed(t.x, t.y, 1) + dot4add_i8packed(t.x, t.y, 1); }"),
        row("`dot2add`", DXC, Pixel, Translated, "",
            "float4 main(float4 t : TEXCOORD0) : SV_Target { return dot2add((float16_t2)t.xy, (float16_t2)t.zw, 1); }"),
        row("`pack_u8`, `pack_s8`, `pack_clamp_u8`, `pack_clamp_s8`, `unpack_u8u32`, `unpack_s8s32`", DXC, Pixel, Translated, "modern/packed_bytes",
            "float4 main(nointerpolation int4 t : T) : SV_Target { return unpack_u8u32(pack_u8((uint4)t)) + unpack_s8s32(pack_s8(t)) + unpack_u8u32(pack_clamp_u8(t)) + unpack_s8s32(pack_clamp_s8(t)); }"),
        row("`unpack_u8u16`, `unpack_s8s16`", DXC, Pixel, Translated, "",
            "float4 main(nointerpolation int4 t : T) : SV_Target { return unpack_u8u16(pack_u8((uint4)t)) + unpack_s8s16(pack_s8(t)); }"),
        row("`msad4`", D3D11_UP, Pixel, Translated, "modern/byte_differences",
            "float4 main(nointerpolation uint4 t : T) : SV_Target { return msad4(t.x, t.yz, t); }"),
        row("`AddUint64`", D3D11_UP, Pixel, Translated, "modern/add_uint64",
            "float4 main(nointerpolation uint4 t : T) : SV_Target { return AddUint64(t.xy, t.zw).xyxy; }"),
        row("`select`, `and`, `or`", DXC, Pixel, Translated, "modern/select_and_or",
            "float4 main(float4 t : TEXCOORD0) : SV_Target { return select(and(t > 0, or(t < 2, t > 3)), t, 1); }"),
        row("`clip`", ALL, Pixel, Translated, "",
            "float4 main(float4 t : TEXCOORD0) : SV_Target { clip(t.xy - 0.5); return t; }"),
        row("`ddx`, `ddy`, `fwidth`", ALL, Pixel, Translated, "modern/derivatives modern/derivative_quad d3d9/derivative_quad",
            "float4 main(float4 t : TEXCOORD0) : SV_Target { return ddx(t) + ddy(t) + fwidth(t); }"),
        row("`ddx_coarse`, `ddy_coarse`, `ddx_fine`, `ddy_fine`", D3D11_UP, Pixel, Translated, "modern/derivative_forms modern/fine_derivatives",
            "float4 main(float4 t : TEXCOORD0) : SV_Target { return ddx_coarse(t) + ddy_coarse(t) + ddx_fine(t) + ddy_fine(t); }"),
        row("`ddx` in a compute shader", DXC, Compute, NoEquivalent("only in a pixel shader"), "",
            "RWStructuredBuffer<float> o; [numthreads(8, 8, 1)] void main(uint3 i : SV_DispatchThreadID) { o[i.x] = ddx(i.x * 0.5); }"),
        row("`EvaluateAttributeAtSample`", D3D11_UP, Pixel, NoEquivalent("EvaluateAttributeAtSample"), "",
            "float4 main(float4 t : T) : SV_Target { return EvaluateAttributeAtSample(t, 1); }"),
        row("`EvaluateAttributeCentroid`", D3D11_UP, Pixel, NoEquivalent("EvaluateAttributeCentroid"), "",
            "float4 main(float4 t : T) : SV_Target { return EvaluateAttributeCentroid(t); }"),
        row("`EvaluateAttributeSnapped`", D3D11_UP, Pixel, NoEquivalent("EvaluateAttributeSnapped"), "",
            "float4 main(float4 t : T) : SV_Target { return EvaluateAttributeSnapped(t, int2(1, 1)); }"),
        row("`GetAttributeAtVertex`", DXC, Pixel, NoEquivalent("GetAttributeAtVertex"), "",
            "float4 main(nointerpolation float4 t : T) : SV_Target { return GetAttributeAtVertex(t, 1); }"),
        row("`GetRenderTargetSampleCount`", D3D11_UP, Pixel, NoEquivalent("GetRenderTargetSampleCount"), "",
            "float4 main() : SV_Target { return GetRenderTargetSampleCount(); }"),
        row("`GetRenderTargetSamplePosition`", D3D11_UP, Pixel, NoEquivalent("GetRenderTargetSamplePosition"), "",
            "float4 main() : SV_Target { return GetRenderTargetSamplePosition(0).xyxy; }"),
        row("`IsHelperLane`", DXC, Pixel, NoEquivalent("IsHelperLane"), "",
            "float4 main() : SV_Target { return IsHelperLane(); }"),
        row("`CheckAccessFullyMapped`", D3D11_UP, Pixel, NoEquivalent("CheckAccessFullyMapped"), "",
            "float4 main(nointerpolation uint s : S) : SV_Target { return CheckAccessFullyMapped(s); }"),
        row("`noise`, for texture shaders only", D3D9, Pixel, NoEquivalent("noise"), "",
            "float4 main(float4 t : TEXCOORD0) : COLOR0 { return noise(t); }"),
        row("`printf`", D3D11, Compute, NoEquivalent("strings"), "",
            "[numthreads(1, 1, 1)] void main() { printf(\"text\"); }"),
        row("`errorf`", D3D11, Compute, NoEquivalent("strings"), "",
            "[numthreads(1, 1, 1)] void main() { errorf(\"text\"); }"),
        row("`abort`", D3D11, Compute, NoEquivalent("abort"), "",
            "[numthreads(1, 1, 1)] void main() { abort(); }"),
    ]),
    ("Wave and quad functions", &[
        row("`WaveGetLaneCount`, `WaveGetLaneIndex`, `WaveIsFirstLane`", DXC, Compute, Translated, "compute/waves",
            "RWStructuredBuffer<uint> o; [numthreads(64, 1, 1)] void main(uint i : SV_GroupIndex) { o[i] = WaveGetLaneCount() + WaveGetLaneIndex() + WaveIsFirstLane(); }"),
        row("`WaveActiveSum`, `Product`, `Min`, `Max`, `BitAnd`, `BitOr`, `BitXor`", DXC, Compute, Translated, "compute/waves",
            "RWStructuredBuffer<uint> o; [numthreads(64, 1, 1)] void main(uint i : SV_GroupIndex) { o[i] = WaveActiveSum(i) + WaveActiveProduct(i) + WaveActiveMin(i) + WaveActiveMax(i) + WaveActiveBitAnd(i) + WaveActiveBitOr(i) + WaveActiveBitXor(i); }"),
        row("`WaveActiveAnyTrue`, `AllTrue`, `AllEqual`, `Ballot`, `CountBits`", DXC, Compute, Translated, "compute/waves",
            "RWStructuredBuffer<uint> o; [numthreads(64, 1, 1)] void main(uint i : SV_GroupIndex) { bool b = i > 9; o[i] = WaveActiveAnyTrue(b) + WaveActiveAllTrue(b) + WaveActiveAllEqual(i) + WaveActiveBallot(b).x + WaveActiveCountBits(b); }"),
        row("`WavePrefixSum`, `WavePrefixProduct`, `WavePrefixCountBits`", DXC, Compute, Translated, "compute/waves",
            "RWStructuredBuffer<uint> o; [numthreads(64, 1, 1)] void main(uint i : SV_GroupIndex) { o[i] = WavePrefixSum(i) + WavePrefixProduct(i) + WavePrefixCountBits(i > 9); }"),
        row("`WaveReadLaneAt`, `WaveReadLaneFirst`", DXC, Compute, Translated, "compute/waves",
            "RWStructuredBuffer<uint> o; [numthreads(64, 1, 1)] void main(uint i : SV_GroupIndex) { o[i] = WaveReadLaneAt(i, 1) + WaveReadLaneFirst(i); }"),
        row("`QuadReadAcrossX`, `QuadReadAcrossY`, `QuadReadAcrossDiagonal`, `QuadReadLaneAt`", DXC, Compute, Translated, "compute/waves",
            "RWStructuredBuffer<uint> o; [numthreads(64, 1, 1)] void main(uint i : SV_GroupIndex) { o[i] = QuadReadAcrossX(i) + QuadReadAcrossY(i) + QuadReadAcrossDiagonal(i) + QuadReadLaneAt(i, 2); }"),
        row("`QuadAny`, `QuadAll` and wave functions in a pixel shader", DXC, Pixel, Translated, "",
            "float4 main(float4 t : T) : SV_Target { return QuadAny(t.x > 0) + QuadAll(t.y > 0) + WaveActiveSum(t); }"),
        row("Wave functions in a vertex shader", DXC, Vertex, NoEquivalent("WaveActiveSum"), "",
            "float4 main(float4 t : T) : SV_Position { return WaveActiveSum(t); }"),
        row("`WaveMatch`", DXC, Compute, Parsed("WaveMatch"), "",
            "RWStructuredBuffer<uint> o; [numthreads(64, 1, 1)] void main(uint i : SV_GroupIndex) { o[i] = WaveMatch(i & 3).x; }"),
        row("`WaveMultiPrefixSum`", DXC, Compute, Parsed("WaveMultiPrefixSum"), "",
            "RWStructuredBuffer<uint> o; [numthreads(64, 1, 1)] void main(uint i : SV_GroupIndex) { o[i] = WaveMultiPrefixSum(i, (uint4)1); }"),
        row("`WaveMultiPrefixCountBits`", DXC, Compute, Parsed("WaveMultiPrefixCountBits"), "",
            "RWStructuredBuffer<uint> o; [numthreads(64, 1, 1)] void main(uint i : SV_GroupIndex) { o[i] = WaveMultiPrefixCountBits(i > 9, (uint4)1); }"),
    ]),
    ("Ray tracing", &[
        row("`RaytracingAccelerationStructure`", DXC, Compute, NoEquivalent("RaytracingAccelerationStructure"), "",
            "RaytracingAccelerationStructure a; [numthreads(1, 1, 1)] void main() { a; }"),
        row("`RayDesc`", DXC, Compute, NoEquivalent("RayDesc"), "",
            "RWStructuredBuffer<float> o; [numthreads(1, 1, 1)] void main() { RayDesc r; r.TMin = 1; o[0] = r.TMin; }"),
        row("`RayQuery`", DXC, Compute, NoEquivalent("RayQuery"), "",
            "RaytracingAccelerationStructure a; [numthreads(1, 1, 1)] void main() { RayQuery<RAY_FLAG_NONE> q; q.Proceed(); }"),
        row("Ray generation, hit and miss shaders", DXC, Other, NoEquivalent("ray tracing"), "",
            "RWTexture2D<float4> o; [shader(\"raygeneration\")] void main() { o[DispatchRaysIndex().xy] = 0; }"),
    ]),
    ("Effect files", &[
        row("`technique`, `pass`, without an effect", ALL, Pixel, Translated, "",
            "float4 main() : SV_Target { return 1; } technique T { pass P { PixelShader = compile ps_3_0 main(); ZEnable = false; } }"),
        row("`technique11`, without an effect", D3D11_UP, Pixel, Translated, "d3d11/effect_file",
            "float4 main() : SV_Target { return 1; } technique11 T { pass P { SetPixelShader(CompileShader(ps_5_0, main())); } }"),
        row("Annotations, without an effect", FXC, Pixel, Translated, "d3d11/effect_file",
            "float a <string Name = \"x\"; float Max = 2;>; float4 main() : SV_Target { return a; }"),
        row("State objects and strings that no code reads", D3D11, Pixel, Translated, "d3d11/effect_file",
            "BlendState b { BlendEnable[0] = TRUE; }; RasterizerState r { CullMode = None; }; DepthStencilState d { DepthEnable = FALSE; }; string name = \"x\"; float4 main() : SV_Target { return 1; }"),
    ]),
];

const INTRO: &str = "\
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
- **Translates**: the types are checked and WGSL comes out. \"Not yet\" and \"no equivalent\"
  are errors with the text that follows; \"no equivalent\" means that WebGPU has nothing that
  could stand for the feature. Most such code is an error only when the entry point needs
  it. A type or a function that wgslift does not know is an error in the whole file.
- **Validates**: naga accepts the WGSL.
- **Compared with Direct3D**: cases of [the conformance suite](../conformance/README.md)
  that run the feature through FXC or DXC on Direct3D and through wgslift on a GPU, and
  compare all results. The cases in `d3d9/` use the `d3d9` dialect, most in `d3d11/` and a few
  in `modern/` use `d3d11`, and the others use `modern`. The suite needs a GPU, so this
  test checks only that the case exists, is not a known failure and has a dialect of the row.

[semantics.md](semantics.md) says how exact the translation is.
";

/// The text of every file that a shader includes.
const COMMON: &str = "#pragma once\n#define ONE 1\n";

struct Common;

impl IncludeResolver for Common {
    fn resolve(&mut self, path: &str, _: bool, _: &str) -> Result<(String, String), String> {
        Ok((path.to_string(), COMMON.to_string()))
    }
}

/// The names in the backticks of `row` that its shader does not use.
fn unused_names(row: &Row) -> Vec<&'static str> {
    let code = row.feature.split('`').skip(1).step_by(2);
    let names = code.flat_map(|c| c.split(|c: char| !c.is_alphanumeric() && c != '_'));
    let used = |name: &str| row.source.contains(name) || COMMON.contains(name);
    names.filter(|name| name.len() > 1 && !used(name)).collect()
}

/// The dialect that the conformance suite translates a case with.
fn dialect_of(case: &str) -> Rules {
    let has = |directive: &str| case.lines().any(|line| line.trim_end() == directive);
    if has("//! dialect d3d9") {
        D3d9
    } else if has("//! hlsl 2018") {
        D3d11
    } else {
        Modern
    }
}

/// Checks the state of `row` in one dialect. Gives the first warning, or the error that
/// the state names.
fn check(row: &Row, rules: Rules) -> Result<Option<String>, String> {
    let dialect = match rules {
        D3d9 => Dialect::d3d9_legacy(),
        D3d11 => Dialect::d3d11(),
        Modern => Dialect::modern(),
    };
    let options = wgslift::syntax::Options {
        includes: Some(&mut Common),
        fxc: dialect.fxc,
        ..Default::default()
    };
    let parsed = parse("test.hlsl", row.source, options).diagnostics;
    if let Some(error) = parsed.iter().find(|d| d.severity == Severity::Error) {
        return Err(format!("does not parse: {}", error.message));
    }
    let mut common = Common;
    let options = Options {
        stage: match row.stage {
            Vertex => Stage::Vertex,
            Compute => Stage::Compute,
            Pixel | Other => Stage::Fragment,
        },
        dialect,
        includes: Some(&mut common),
        target: Target::Naga,
        bindings: Bindings::Registers(RegisterShifts::default()),
        ..Options::default()
    };
    match (row.state, translate("test.hlsl", row.source, options)) {
        (Translated, Ok(output)) => {
            validate(&output.wgsl)?;
            Ok(output.diagnostics.into_iter().next().map(|d| d.message))
        }
        (Translated, Err(failed)) => Err(format!("does not translate:\n{failed}")),
        (Parsed(_) | NoEquivalent(_), Ok(_)) => {
            Err("translates now: change the state to `Translated`".to_string())
        }
        (Parsed(name) | NoEquivalent(name), Err(failed)) => {
            let errors = failed.diagnostics.iter();
            let mut errors = errors.filter(|d| d.severity == Severity::Error);
            match errors.find(|d| d.message.contains(name)) {
                Some(error) => Ok(Some(error.message.clone())),
                None => Err(format!("no error contains `{name}`:\n{failed}")),
            }
        }
    }
}

fn validate(wgsl: &str) -> Result<(), String> {
    let module = naga::front::wgsl::parse_str(wgsl).map_err(|e| e.emit_to_string(wgsl))?;
    let features = Capabilities::SUBGROUP
        | Capabilities::PRIMITIVE_INDEX
        | Capabilities::CLIP_DISTANCES
        | Capabilities::SHADER_FLOAT16_IN_FLOAT32;
    Validator::new(ValidationFlags::all(), Capabilities::default() | features)
        .subgroup_stages(ShaderStages::COMPUTE | ShaderStages::FRAGMENT)
        .subgroup_operations(SubgroupOperationSet::all())
        .validate(&module)
        .map(|_| ())
        .map_err(|e| e.emit_to_string(wgsl))
}

/// The line of `row` in the page.
fn line(row: &Row, message: Option<&str>) -> String {
    let dialects = row.dialects.iter().map(|d| match d {
        D3d9 => "d3d9",
        D3d11 => "d3d11",
        Modern => "modern",
    });
    let dialects = dialects.collect::<Vec<_>>().join(", ");
    let stage = match row.stage {
        Pixel => "pixel",
        Vertex => "vertex",
        Compute => "compute",
        Other => "other",
    };
    let message = message.unwrap_or_default().replace('|', "\\|");
    let links = row.cases.split_whitespace();
    let links = links.map(|case| format!("[{case}](../conformance/cases/{case}.hlsl)"));
    let links = match row.cases {
        "" => "no".to_string(),
        _ => links.collect::<Vec<_>>().join(", "),
    };
    let results = match row.state {
        Translated if message.is_empty() => format!("yes | yes | {links}"),
        Translated => format!("yes, with a warning: {message} | yes | {links}"),
        Parsed(_) => format!("**not yet**: {message} | |"),
        NoEquivalent(_) => format!("**no equivalent**: {message} | |"),
    };
    format!(
        "| {} | {dialects} | {stage} | yes | {results} |\n",
        row.feature
    )
}

#[test]
fn every_feature_has_its_state() {
    let mut wrong = String::new();
    let mut tables = String::new();
    let mut counts = [0; 4];
    let mut names = HashSet::new();
    for (group, rows) in GROUPS {
        write!(
            tables,
            "\n## {group}\n\n\
             | Feature | Dialects | Stage | Parses | Translates | Validates | Compared with Direct3D |\n\
             | --- | --- | --- | --- | --- | --- | --- |\n"
        )
        .unwrap();
        for row in *rows {
            assert!(names.insert(row.feature), "{} is there twice", row.feature);
            let unused = unused_names(row);
            if !unused.is_empty() {
                writeln!(wrong, "{}: the shader has no {unused:?}", row.feature).unwrap();
            }
            // The first error can hide the others, so it proves the state of one feature.
            if !matches!(row.state, Translated) && row.feature.contains("`, `") {
                writeln!(wrong, "{}: needs a row for each name", row.feature).unwrap();
            }
            let results = row.dialects.iter().map(|&rules| check(row, rules));
            match results.collect::<Result<Vec<_>, _>>() {
                Ok(messages) if messages.iter().any(|m| *m != messages[0]) => {
                    writeln!(wrong, "{}: {messages:?} differ", row.feature).unwrap();
                }
                Ok(messages) => tables += &line(row, messages[0].as_deref()),
                Err(problem) => writeln!(wrong, "{}: {problem}", row.feature).unwrap(),
            }
            counts[match row.state {
                Translated if !row.cases.is_empty() => 0,
                Translated => 1,
                Parsed(_) => 2,
                NoEquivalent(_) => 3,
            }] += 1;
        }
    }
    assert!(wrong.is_empty(), "\n{wrong}");
    let [compared, translated, parsed, none] = counts;
    let page = format!(
        "{INTRO}\n| State | Rows |\n| --- | --- |\n\
         | Translates, and a case compares it with Direct3D | {compared} |\n\
         | Translates, and naga validates it | {translated} |\n\
         | Not yet | {parsed} |\n| No equivalent | {none} |\n{tables}"
    );

    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    if !root.join("conformance").exists() {
        // The published crate has only its own files.
        return;
    }
    let known = std::fs::read_to_string(root.join("conformance/tests/cases.rs")).unwrap();
    for row in GROUPS.iter().flat_map(|(_, rows)| rows.iter()) {
        for case in row.cases.split_whitespace() {
            let file = root.join(format!("conformance/cases/{case}.hlsl"));
            let Ok(text) = std::fs::read_to_string(&file) else {
                panic!("{}: there is no case {case}", row.feature);
            };
            let fails = known.contains(&format!("\"{case}.hlsl\""));
            assert!(!fails, "{}: {case} is a known failure", row.feature);
            let tested = row.dialects.contains(&dialect_of(&text));
            assert!(tested, "{}: {case} has another dialect", row.feature);
        }
    }
    let file = root.join("docs/features.md");
    if std::env::var_os("WGSLIFT_WRITE_DOCS").is_some() {
        std::fs::write(&file, &page).unwrap();
    }
    let written = std::fs::read_to_string(&file).unwrap_or_default();
    assert!(
        written.replace("\r\n", "\n") == page,
        "docs/features.md is old: run this test with WGSLIFT_WRITE_DOCS=1"
    );
}
