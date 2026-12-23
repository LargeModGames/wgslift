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

Change a file or an include while the window is open: all pipelines are made again. After
an error the old ones stay and the diagnostics are printed. This is also so when wgpu
rejects the new shaders, or when they need a resource or a variable that the program does
not have.

The tests draw the scene on the CPU too, with a rasterizer and the same formulas in Rust
(`tests/reference`):

- For each object, 999 of 1000 pixels must have its id, and 95 % must have the color of
  the CPU within 5 %, or 99.8 % on the ground. This covers the instances, the bones, the
  materials, the shadows and the lights. The textures are smooth ones here, because the
  CPU has no mips.
- With the real textures, the sky must match except at the horizon, and each pixel must be
  what `post.hlsl` makes of the linear colors and the ids, within one of 255 steps.
- Two frames must be equal. Both back ends must be almost equal.
- One test changes the shaders on disk. It also turns the light culling off, which must
  not change the image.

A missing barrier may not fail a test, because the GPU can be right by luck.

## The compute shaders

`shaders/compute` has a radix sort (4 bits in each pass, with a prefix sum), a separable
filter, a matrix product and a histogram. Each output is checked against the CPU: the
integers are equal, and the floats are inside the bound that the rounding of WGSL gives.

`cargo run -- compute` prints the time of the translation, of the pipelines and of the
GPU. For the largest size it compares three variants: `Options::bounds_checks` on and
off, and WGSL that was written by hand with the same algorithm. It prints the median and
the 5th to 95th percentile.

## Use `src/bridge.rs` in an engine

`bridge.rs` turns a `Reflection` into wgpu objects. It uses nothing else of this crate, so
copy it. Everything is found by its HLSL name.

1. Translate each stage. By default wgslift counts the bindings of each shader from 0, so
   give the pixel shader another `Options::group`, and the locations of the vertex shader:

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
   let mut frame = Uniforms::new([&vertex.reflection, &pixel.reflection], "PerFrame");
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

   `set` is an error when the name, the type or the number of components is wrong. It does
   nothing when no shader uses the buffer, and `bind` skips such a buffer.

What to know:

- `Interface::new` and `bind` call wgpu, which reports a wrong resource as a validation
  error. Use an error scope when the shaders can change, as `Gpu::checked` does.
- A constant buffer that both stages use has a binding in both groups, and `bind` gives
  them the same buffer. With `Options::bindings` set to `Bindings::Registers`, the numbers
  come from `register(...)`. Both stages can then share a group and that binding, if they
  use no register for two things.
- When a buffer has the same name in both stages and another layout, as `$Globals` often
  has, pass `$Globals@0` for group 0 and `$Globals@1` for group 1. This works for each
  resource.
- `a[1]` is an element of an array of resources and `b.counter` the counter of a buffer. A
  Direct3D 9 sampler needs a texture view and a sampler, both with its name.
- `check_varyings` accepts a pixel shader that reads only the first components of a
  varying, as Direct3D and wgpu do. WebGPU in a browser needs the same type.
- The demo makes the bind groups and the constant buffers for each draw. An engine keeps
  them.
- `SampleType::Float` becomes a filterable texture and each sampler a filtering one. For
  a format that cannot be filtered, such as `R32Float`, change both in `binding_type`.
- An engine that binds by slot compares `Binding::register` instead of the name.
- Direct3D counts a clockwise triangle as front: set `FrontFace::Cw`.
