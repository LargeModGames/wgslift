# Roadmap

The goal is to translate every HLSL shader that WebGPU can run, with the results of
Direct3D. [docs/features.md](docs/features.md) lists each feature and its state. A test
checks that list.

## Next

- Resources in global structs and in arrays of structs, and arrays of constant buffers.
- Values of an interface type, and `using namespace`.
- 16-bit and 64-bit members in buffers.
- An `RWStructuredBuffer` that a vertex shader only reads. It can be a read-only buffer in WGSL.
- `f16` in the WGSL where the device has it. Today 16-bit floats become 32-bit floats, with
  a warning.

The order can change. An [issue](https://github.com/LargeModGames/wgslift/issues) with a
shader that needs one of these moves it up. A C interface for engines in other languages and
an npm package are possible later. They have no date.

## Waiting for WebGPU

These have no form in WebGPU, so wgslift reports them as errors:

- geometry, hull, domain, mesh and amplification shaders
- ray tracing and ray queries
- resource arrays without a size (bindless)
- atomic operations on textures

## Not planned

- Other source languages than HLSL and other targets than WGSL.
- An optimizer. The WGSL compiler behind WebGPU and the driver do that work.
- Pipeline state, techniques and passes of effect files as data for the host. wgslift reads
  effect files and translates their functions.
