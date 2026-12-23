# Use it with Bevy

[`examples/bevy`](../examples/bevy) has a loader for `.hlsl` files, for Bevy 0.20. With it, a
material names an HLSL file where it would name a WGSL file:

<!-- from: examples/bevy/src/main.rs -->
```rust
#[derive(Asset, TypePath, AsBindGroup, Clone)]
struct RimMaterial {
    #[uniform(0)]
    color: LinearRgba,
    #[uniform(0)]
    rim: LinearRgba,
}

impl Material for RimMaterial {
    fn fragment_shader() -> ShaderRef {
        "shaders/rim.hlsl".into()
    }
}
```

<!-- from: examples/bevy/assets/shaders/rim.hlsl -->
```hlsl
#include "common.hlsli"

cbuffer Rim : register(b0) {
    float4 color;
    float4 rim;
};

float4 main(Varying v) : SV_Target {
    // The faces that point away from the light get the color of the rim.
    float light = saturate(dot(normalize(v.normal), normalize(float3(1, 2, 3))));
    return lerp(rim, color, light);
}
```

```sh
cd examples
cargo run -p bevy-material
```

Copy [`hlsl.rs`](../examples/bevy/src/hlsl.rs) into your project and add its plugin. wgslift has
no crate for Bevy.

## How the two fit together

The loader translates the pixel shader and gives Bevy a normal WGSL shader. The options say where
Bevy expects things:

<!-- from: examples/bevy/src/hlsl.rs -->
```rust
fn options(includes: &mut Includes) -> Options<'_> {
    let same = RegisterShifts {
        b: 0,
        t: 0,
        s: 0,
        u: 0,
        ..Default::default()
    };
    let location = |(semantic, location): (&str, u32)| (semantic.to_string(), location);
    Options {
        // The group of materials. In the source, `register(t1)` is `#[texture(1)]`.
        group: bevy::pbr::MATERIAL_BIND_GROUP_INDEX as u32,
        bindings: Bindings::Registers(same),
        // The outputs of the vertex shader of Bevy.
        locations: [("WORLDPOS", 0), ("NORMAL", 1), ("TEXCOORD", 2)]
            .map(location)
            .to_vec(),
        target: Target::Naga,
        includes: Some(includes),
        ..Default::default()
    }
}
```

- **Bindings.** The number in `register` is the number in `#[uniform(0)]`, `#[texture(1)]` or
  `#[sampler(2)]`. Do not use one number for a `t` and an `s` register.
- **Fields.** Several fields with `#[uniform(0)]` become one struct with the layout of WGSL. A
  `cbuffer` has the same offsets when its members are `float4` and `float4x4`.
- **Inputs.** The vertex shader of Bevy gives the position in the world, the normal and the
  texture coordinates. `common.hlsli` declares the first two.

Bevy reads the included files through its own asset server, so a change of `common.hlsli` also
loads the shader again when the feature `file_watcher` is on.

## What does not work

- `#import` of Bevy, so an HLSL shader cannot call the lighting functions or read the view of
  Bevy.
- `ShaderDefs` of a material. A macro has to be in the source.
