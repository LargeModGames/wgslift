# Guides

Start here:

- [Getting started](getting-started.md): one shader on the command line and in Rust.
- [Dialects](dialects.md): which rules your shaders need. Read this one before you translate
  old shaders.
- [Troubleshooting](troubleshooting.md): messages, wrong pictures, and what to do.

Use it in:

- [wgpu](wgpu.md)
- [Bevy](bevy.md)
- [a web page](browser.md)
- [build.rs, CMake, C++, C# and Vite](build-scripts.md)
- [an engine](engine-integration.md): includes, permutations, caches, hot reload, shaders of
  users

Look up:

- [The command line](cli.md)
- [Matrices and layouts](layouts.md)
- [Bindings and reflection](reflection.md), with the JSON
- [Direct3D 9 effects](direct3d9.md)
- [Features](features.md): what works, row by row
- [Semantics](semantics.md): how each operation translates, and what differs from Direct3D
- [How it is tested](testing.md)
- [Benchmarks](benchmarks.md): coverage, speed and execution, next to DXC, Slang, glslang, CrossTL and OneShader
- [Migrating from 0.2](migrating-from-0.2.md)

The API is on [docs.rs](https://docs.rs/wgslift).
