# wgslift-demos

Two programs that translate HLSL while they run, with the public API of wgslift and
wgpu 30. They are also integration tests.

The crate is not a member of the main workspace: it needs a GPU.

## Run them

```sh
cd demos
cargo run -- scene
cargo run -- scene --frames 1 --png out.png
cargo run -- compute
```

- `scene` opens a window. With `--png` it draws without one and writes the last of the
  `--frames`, which are 1/60 s apart. In a window `--frames` closes it after that many.
- `--backend dx12`, `vulkan` or `metal` chooses the back end.
- `cargo test` runs both without a window, on DirectX 12 and Vulkan on Windows. A back
  end without an adapter prints `skipped`.

wgpu compiles for DirectX 12 with FXC, unless it finds `dxcompiler.dll` on the `PATH`
and `WGPU_DX12_COMPILER=dxc` is set. FXC has no wave functions.

## The scene

`shaders/scene` is written like the shaders of a Direct3D 11 engine: one shared include,
constant buffers for the frame, the object, the material and the bones, and `#define`
permutations.

| File | What it shows |
| --- | --- |
| `common.hlsli` | `cbuffer`s with a matrix, a `bool` and an array, a struct with methods |
| `mesh.hlsl` | instances and a matrix palette, `packoffset`, texture arrays, a cube map, a comparison sampler, two render targets |
| `cull.hlsl` | one thread group for each tile, `groupshared` and `InterlockedOr` |
| `sky.hlsl` | a triangle from `SV_VertexID` |
| `post.hlsl` | downsample, blur and tone map, and an outline from the texture with the object ids |

Change a file while the window is open: the pipelines that use it, also through an
include, are made again. After an error the old pipeline stays and the diagnostics are
printed.

The tests compare the image with rays that are traced on the CPU: the silhouette of the
sphere, its shadow on the ground, no NaN, two equal frames, and the same image from both
back ends. One test changes the shaders on disk.

## The compute shaders

`shaders/compute` has a radix sort (4 bits in each pass, with a prefix sum), a separable
filter, a matrix product and a histogram. Each output is checked against the CPU: the
integers are equal, and the floats are inside the bound that the rounding of WGSL gives.

`cargo run -- compute` prints the time of the translation, of the pipelines and of the
GPU. For the largest size it compares three variants: `Options::bounds_checks` on and
off, and WGSL that was written by hand.

## Use `src/bridge.rs` in an engine

`bridge.rs` turns a `Reflection` into wgpu objects. It uses nothing else of this crate, so
copy it. Everything is found by its HLSL name.

1. Translate each stage. wgslift counts the bindings of each shader from 0, so give the
   pixel shader another `Options::group`, and the locations of the vertex shader:

   ```rust
   let vertex = translate(name, hlsl, Options { stage: Stage::Vertex, ..options() })?;
   let pixel = Options {
       stage: Stage::Fragment,
       group: 1,
       locations: bridge::varying_locations(&vertex.reflection),
       ..options()
   };
   let pixel = translate(name, hlsl, pixel)?;
   bridge::check_varyings(&vertex.reflection, &pixel.reflection)?;
   ```

2. Ask for the device with `Needs`: add each reflection, then use its `features` and
   `limits`.
3. Make the pipeline with `Interface::new`, `vertex_attributes` and `color_targets`.
   `vertex_attributes` takes the semantics of the vertex buffers, like
   `D3D11_INPUT_ELEMENT_DESC`.
4. Write the constant buffers and bind:

   ```rust
   let mut frame = Uniforms::new(&vertex.reflection, "PerFrame")?;
   frame.set("g_viewProj", &rows)?; // row by row
   frame.set("g_lights[2].color", &[1.0f32, 0.5, 0.2])?;
   queue.write_buffer(&buffer, 0, &frame.bytes);
   let resources = [
       ("PerFrame", buffer.as_entire_binding()),
       ("g_albedo", BindingResource::TextureView(&albedo)),
   ];
   for (index, group) in (0..).zip(interface.bind(&device, &resources)?) {
       pass.set_bind_group(index, &group, &[]);
   }
   ```

   `set` is an error when the name, the type or the number of components is wrong.

What to know:

- A constant buffer that both stages use has a binding in both groups. Bind the same
  buffer twice.
- The demo makes the bind groups and the constant buffers for each draw. An engine keeps
  them.
- `SampleType::Float` becomes a filterable texture and each sampler a filtering one. For
  a format that cannot be filtered, such as `R32Float`, change both in `binding_type`.
- An engine that binds by slot compares `Binding::register` instead of the name.
- Direct3D counts a clockwise triangle as front: set `FrontFace::Cw`.
