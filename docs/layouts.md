# Matrices and layouts

In the dialects `modern` and `d3d11`, every buffer has the offsets that the Direct3D compiler
reports: DXC for `modern`, the default, and FXC for `d3d11`. When your host fills a `cbuffer` or
a `StructuredBuffer` by these offsets today, it uploads the same bytes to WebGPU. Take the
dialect of your compiler, because FXC and DXC [differ in a few types](#where-fxc-and-dxc-differ).

A typed buffer, `Buffer<T>` or `RWBuffer<T>`, is the exception. In Direct3D its view has a
format, and WebGPU has no such views. In WGSL each component has 32 bits, so data in another
format, such as RGBA8, needs a conversion before the upload.

The dialect `d3d9` has other rules: see [Direct3D 9 effects](direct3d9.md#uniforms).

## Constant buffers

<!-- file: material.hlsl -->
```hlsl
cbuffer Material : register(b0) {
    float roughness;
    float3 color;
    float2 scale;
    float3 light;
    float weights[3];
    float last;
    float4x4 world;
    row_major float3x4 bone;
    bool shiny;
};

float4 main(float4 p : TEXCOORD0) : SV_Target {
    float3 v = mul(bone, mul(world, p)) * light + color;
    float w = weights[0] + weights[2] + last + roughness;
    return shiny ? float4(v, w) : scale.xyxy;
}
```

| Member | Offset | Why |
| --- | --- | --- |
| `roughness` | 0 | |
| `color` | 4 | a `float` and a `float3` fit in 16 bytes. WGSL would put a `vec3f` at 16 |
| `scale` | 16 | |
| `light` | 32 | at 24 it would reach into the next 16 bytes, so it starts there |
| `weights` | 48 | an element every 16 bytes: 48, 64, 80 |
| `last` | 84 | directly behind the last element, inside of its 16 bytes |
| `world` | 96 | 4 columns |
| `bone` | 160 | 3 rows, because of `row_major` |
| `shiny` | 208 | 4 bytes: 0 is false, every other value is true |

<!-- run: wgslift material.hlsl -o material.wgsl --reflect material.json --validate -->

wgslift finds a WGSL type that has these offsets and reads the values out of it. You see
that in the struct:

<!-- output: material.wgsl -->
```wgsl
...
struct Material_buffer {
    roughness_color: vec4<f32>,
    scale: vec2<f32>,
    light: vec3<f32>,
    weights_last: array<vec4<f32>, 3>,
    world: mat4x4<f32>,
    bone: mat3x4<f32>,
    shiny: u32,
}
...
```

The size of a uniform buffer is rounded up to a multiple of 16 bytes, here to 224. It is `size` in
the reflection. Make the buffer at least that large, also when the struct in the host ends at 212.

`packoffset(c4.y)` works as in Direct3D. One form is an error: a member in the free bytes between
the elements of an array or the lines of a matrix, such as `float m[3] : packoffset(c0);` with
`float2 b : packoffset(c1.y);`.

### The struct in the host

A `#[repr(C)]` struct in Rust or a struct in C++ does not know these rules. Compare its offsets
with the table or with the reflection:

- Add a field for each gap, such as the 8 bytes between `scale` and `light`.
- A `bool` takes 4 bytes. Use a `u32`.
- Each element of an array starts at a multiple of 16 bytes, and so does each column of a matrix, or
  each row with `row_major`. So `weights` is a `[[f32; 4]; 3]` and not a `[f32; 3]`, and a
  `float3x3` takes three times 4 floats.
- There is no gap behind the last element, column or row. So `last` is the second float in the
  last element of `weights`, and not a field of its own.

In JavaScript, the index in a `Float32Array` is the offset divided by 4. For an `int`, a `uint` or
a `bool`, use an `Int32Array` or a `Uint32Array` on the same `ArrayBuffer`.

### Where FXC and DXC differ

| In a `cbuffer` | FXC, `d3d11` | DXC, `modern` |
| --- | --- | --- |
| `struct S { float a; row_major float1x3 m; };` | `m` at 4 | `m` at 16 |
| `struct S { float a; row_major float3x1 m; };` | `m` at 16 | `m` at 4 |
| `float a; bool2x1 m;` | `m` at 4 | `m` at 16 |
| `min16float a[2]; float b;` | `b` at 32 | `b` at 20 |
| `struct S { min16float a; float b; };` | `b` at 16 | `b` at 4 |

These are a `row_major` matrix with one row or one column in a struct, a matrix of `bool` outside of
a struct, and a minimum type in an array or a struct. The `T` of a `ConstantBuffer<T>` is a struct
here. The values behind these types move too. wgslift places every other type in the same way in
both dialects.

On Direct3D 12, the code of DXC reads two types from other places than its own reflection says:
minimum types, and a matrix that does not start at a multiple of 16 bytes. wgslift reads them where
the reflection says. When your host follows the code instead, change it for these two. See
[Buffers](semantics.md#buffers) and [the small differences](semantics.md#approximate).

## Structured buffers

A `StructuredBuffer<T>` has no gaps for 16 bytes: each member follows the one before it. A
`float3` takes 12 bytes, a `float3x3` takes 36, and the stride of the buffer is the size of `T`.
This is the layout of a `#[repr(C)]` struct in Rust or a struct in C++ that has only floats and
ints of 32 bits. It is the same for FXC and DXC.

<!-- file: particles.hlsl -->
```hlsl
struct Particle {
    float3 position;
    float age;
    float3 velocity;
};

RWStructuredBuffer<Particle> particles : register(u0);

[numthreads(64, 1, 1)]
void main(uint3 id : SV_DispatchThreadID) {
    Particle p = particles[id.x];
    p.position += p.velocity / 60;
    p.age += 1.0 / 60;
    particles[id.x] = p;
}
```

<!-- run: wgslift particles.hlsl --reflect particles.json -o particles.wgsl --validate -->
<!-- output: particles.json -->
```json
...
"type": "storage-buffer",
"writable": true,
"stride": 28,
"element": {
...
```

## Matrices

Two questions are often mixed up: where the numbers lie in memory, and on which side the vector
is.

- **Memory.** HLSL holds a matrix by columns, unless the source says `row_major` or
  `#pragma pack_matrix(row_major)`. FXC and DXC can also change this with `/Zpr`. For such a
  shader, use `--pack-matrix row_major`, or set `Dialect::column_major` to `false`.
- **Side.** `mul(m, v)` and `mul(v, m)` keep their meaning. wgslift changes the order in the WGSL
  when the layout needs it.

So a host that transposes its matrices before the upload to Direct3D goes on to do that. A host
that does not transpose them also changes nothing.

A matrix in WGSL is by columns, and `float3x4` in HLSL means 3 rows and 4 columns. The names in
the reflection are the ones of HLSL: `rows`, `columns`, the `stride` from one row or column to
the next, and `columnMajor` (`column_major` in Rust), which says which of the two it is.

## Fill a buffer by name

For a host that does not know the shader when it is built, the reflection has what the table
above says. This gives the offset of each float in a value:

<!-- from: crates/wgslift/examples/uniforms.rs -->
```rust
fn floats(layout: &Layout, start: u32, offsets: &mut Vec<u32>) {
```

[`examples/uniforms.rs`](../crates/wgslift/examples/uniforms.rs) is a complete program that
fills a constant buffer with it.
