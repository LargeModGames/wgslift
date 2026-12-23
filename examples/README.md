# Examples

| Example | What it shows | Run it in its folder |
| --- | --- | --- |
| [`quickstart.rs`](../crates/wgslift/examples/quickstart.rs) | one shader, the WGSL and the bindings | `cargo run -p wgslift --example quickstart` |
| [`uniforms.rs`](../crates/wgslift/examples/uniforms.rs) | fill a constant buffer by the names of its members | `cargo run -p wgslift --example uniforms` |
| [`permutations.rs`](../crates/wgslift/examples/permutations.rs) | includes, macros and every entry point of a file | `cargo run -p wgslift --example permutations` |
| [`wgpu`](wgpu) | draw with an HLSL vertex and pixel shader | `cargo run` |
| [`bevy`](bevy) | an asset loader for `.hlsl` files and a material | `cargo run` |
| [`browser`](browser) | HLSL in a web page | see [the guide](../docs/browser.md) |
| [`build-script`](build-script) | translate in `build.rs` | `cargo run` |
| [`cmake`](cmake) | translate in a CMake build | `cmake -B build -G Ninja && cmake --build build` |
| [`cpp`](cpp) | start the command from C++ and read its JSON | `cmake -B build && cmake --build build` |
| [`csharp`](csharp) | the same from C# | `dotnet run -- ../cmake/shaders/sharpen.hlsl ps` |

The last three need the command: `cargo install wgslift-cli`.

The [demos](../demos/README.md) are larger: a scene with shadows and hot reload, and compute
shaders. The guides in [docs](../docs/README.md) explain the code.
