# Use it with wgpu

The code on this page is from [`examples/wgpu`](../examples/wgpu/src/main.rs), a program that
draws a triangle with an HLSL vertex and pixel shader, for wgpu 31. CI runs it with the back end
of wgpu that draws nothing, which still checks every object.

```sh
cd examples
cargo run -p wgpu-triangle
```

On a GPU it prints the color in the middle of the triangle, `[204, 102, 51, 255]`.

## Translate both stages

<!-- from: examples/wgpu/src/main.rs -->
```rust
fn translate(stage: Stage, entry_point: &str) -> Result<Output, wgslift::Failed> {
    let options = Options {
        stage,
        entry_point: entry_point.to_string(),
        // Both stages find `Frame` at the same place, because `register(b0)` names it.
        bindings: Bindings::Registers(Default::default()),
        target: Target::Naga,
        ..Default::default()
    };
    wgslift::translate("triangle.hlsl", HLSL, options)
}
```

## Make the bind group layout

<!-- from: examples/wgpu/src/main.rs -->
```rust
fn layout_entry(binding: &Binding) -> Result<wgpu::BindGroupLayoutEntry, String> {
    let ty = match &binding.kind {
        BindingKind::UniformBuffer { size, .. } => wgpu::BindingType::Buffer {
            ty: wgpu::BufferBindingType::Uniform,
            has_dynamic_offset: false,
            min_binding_size: wgpu::BufferSize::new(u64::from(*size)),
        },
        BindingKind::Texture {
            dimension: TextureDimension::D2,
            sample_type: SampleType::Float,
            multisampled,
        } => wgpu::BindingType::Texture {
            sample_type: wgpu::TextureSampleType::Float { filterable: true },
            view_dimension: wgpu::TextureViewDimension::D2,
            multisampled: *multisampled,
        },
        BindingKind::Sampler {
            sampler_type: SamplerType::Filtering,
        } => wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
        other => return Err(format!("`{}` is {other:?}", binding.name)),
    };
```

[`demos/src/bridge.rs`](../demos/src/bridge.rs) has a function for every kind of binding and for
the features and limits.

Both stages use one layout, so an entry that both have is visible in both:

<!-- from: examples/wgpu/src/main.rs -->
```rust
let mut entries = BTreeMap::new();
for (output, stage) in [
    (&vertex, wgpu::ShaderStages::VERTEX),
    (&pixel, wgpu::ShaderStages::FRAGMENT),
] {
    for binding in &output.reflection.bindings {
        let (known, entry) = entries
            .entry(binding.binding)
            .or_insert((binding, layout_entry(binding)?));
        if *known != binding {
            let (a, b) = (&known.name, &binding.name);
            return Err(format!("`{a}` and `{b}` need different bindings").into());
        }
        entry.visibility |= stage;
    }
}
```

In Direct3D 11 the two stages can name one register for two resources. This program then returns an
error, and the way out is a group of its own for the pixel shader. A texture that is `float` in one
stage and `unfilterable-float` in the other is no conflict: take `float`.
[Bind groups](engine-integration.md#bind-groups-that-several-shaders-share) has the rules for both.

wgpu can also make the layout from the WGSL, with `layout: None` in the pipeline. That is good for
one pipeline, but its bind groups do not fit another one.

## Make the pipeline

Take the name of the entry point from the reflection. It differs from the HLSL name when that is
a word of WGSL.

<!-- from: examples/wgpu/src/main.rs -->
```rust
entry_point: Some(&pixel.reflection.entry_point),
```

The inputs of the vertex shader have the locations 0, 1, 2 and so on, in the order of the HLSL:

<!-- from: examples/wgpu/src/main.rs -->
```rust
attributes: &wgpu::vertex_attr_array![0 => Float32x3, 1 => Float32x2],
```

Direct3D counts a clockwise triangle as front, and wgpu the other one:

<!-- from: examples/wgpu/src/main.rs -->
```rust
front_face: wgpu::FrontFace::Cw,
```

Clip space and texture coordinates are the same in Direct3D and in WebGPU. Do not flip anything.

## Fill the buffer

A `#[repr(C)]` struct works when it has the offsets of the `cbuffer`, with a field for each gap.
This one has no gap, because `tint` and `brightness` share 16 bytes. `transform` holds the columns
of the matrix:

<!-- from: examples/wgpu/src/main.rs -->
```rust
#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct Frame {
    /// Column by column.
    transform: [[f32; 4]; 4],
    tint: [f32; 3],
    brightness: f32,
}
```

The buffer needs at least the `size` of the reflection, a multiple of 16 bytes. A struct that was
made for FXC needs `Dialect::d3d11()`: the default has the offsets of DXC, and
[a few types differ](layouts.md#where-fxc-and-dxc-differ). [Matrices and layouts](layouts.md) has
the rules.

## Matrices with two columns on Direct3D 12

wgpu on Direct3D 12 loses writes to a matrix with two columns, such as `float2x2` or `float4x2`,
when it is a member of a struct in a local variable. The shader gets the old value, without an
error. This is a defect of naga ([gfx-rs/wgpu#10658](https://github.com/gfx-rs/wgpu/issues/10658)),
which is still in version 31. The same WGSL is right on Vulkan.

Until it is fixed, keep such a matrix in a variable of its own in the HLSL, or use the rows as
`float2` members. When the struct is also the type of a buffer, `float2` members have other offsets
than the matrix, so the host has to change too.

## Wave functions

naga has subgroup functions, but rejects the line `enable subgroups;` that browsers need.
`Target::Naga` leaves it out. Everything else in the WGSL is the same for both. The device
needs `wgpu::Features::SUBGROUP`.
