# Use it in a web page

wgslift has no npm package. You build a small module with
[wasm-bindgen](https://wasm-bindgen.github.io/wasm-bindgen/), which exports what your page needs.
[`examples/browser`](../examples/browser) is a complete page.

When the shaders are known before, translate them in the build, as in
[Node and Vite](build-scripts.md#node-and-vite). The page then needs no module.

The WGSL was tried in Chrome 159 on Windows with an NVIDIA GPU. Firefox and Safari were not tried.

## The module

<!-- from: examples/browser/src/lib.rs -->
```rust
/// Translates `source` and returns JSON with `wgsl` and `reflection`. An error in the
/// shader is an exception with the messages as its text.
#[wasm_bindgen]
pub fn translate(source: &str, stage: &str, entry: &str) -> Result<String, String> {
    let options = Options {
        stage: match stage {
            "vertex" => Stage::Vertex,
            "fragment" => Stage::Fragment,
            "compute" => Stage::Compute,
            other => return Err(format!("unknown stage `{other}`")),
        },
        entry_point: entry.to_string(),
        // Two stages of one pipeline find a resource at the place of its `register(...)`.
        bindings: Bindings::Registers(Default::default()),
        ..Default::default()
    };
    let output = wgslift::translate("shader.hlsl", source, options).map_err(|e| e.to_string())?;
    let result = serde_json::json!({ "wgsl": output.wgsl, "reflection": output.reflection });
    Ok(result.to_string())
}
```

Build it, and serve the folder:

```sh
rustup target add wasm32-unknown-unknown
cd examples/browser
cargo build --release --target wasm32-unknown-unknown
wasm-bindgen ../target/wasm32-unknown-unknown/release/wgslift_browser.wasm --target web --out-dir pkg
python -m http.server
```

`wasm-bindgen` is the program from `cargo install wasm-bindgen-cli`. It must have the version of
the crate `wasm-bindgen` in `Cargo.lock`.

The size of the module depends on the release profile. The times are for one shader of 2.4 KB in
Node.js 26 on a Ryzen 7 7800X3D, measured in turns on 23 December 2026:

| `[profile.release]` | Module | With gzip | Translate |
| --- | --- | --- | --- |
| the default of Cargo | 2.72 MB | 855 KB | 1.38 ms |
| `opt-level = "s"` and the lines below | 1.49 MB | 585 KB | 1.41 ms |
| `opt-level = "z"` and the lines below | 1.17 MB | 479 KB | 1.90 ms |

<!-- from: playground/Cargo.toml -->
```toml
lto = true
codegen-units = 1
panic = "abort"
```

## The page

<!-- from: examples/browser/double.js -->
```js
await init();
const { wgsl, reflection } = JSON.parse(translate(hlsl, "compute", "main"));

const layout = device.createBindGroupLayout({
  entries: layoutEntries(reflection.bindings, GPUShaderStage.COMPUTE),
});
const pipeline = device.createComputePipeline({
  layout: device.createPipelineLayout({ bindGroupLayouts: [layout] }),
  compute: {
    module: device.createShaderModule({ code: wgsl }),
    entryPoint: reflection.entryPoint,
  },
});
```

The words in the reflection are the ones of WebGPU, so the entries need little code:

<!-- from: examples/browser/layout.js -->
```js
function resource(kind) {
  switch (kind.type) {
    case "uniform-buffer":
      return { buffer: { type: "uniform", minBindingSize: kind.size } };
    case "storage-buffer":
      return { buffer: { type: kind.writable ? "storage" : "read-only-storage" } };
    case "counter":
      return { buffer: { type: "storage" } };
    case "texture": {
      const { sampleType, dimension: viewDimension, multisampled } = kind;
      return { texture: { sampleType, viewDimension, multisampled } };
    }
```

[`reflection.d.ts`](../examples/browser/reflection.d.ts) has the types of the reflection for
TypeScript.

## A vertex and a pixel shader

The two stages share one layout. This is from
[`triangle.js`](../examples/browser/triangle.js):

<!-- from: examples/browser/triangle.js -->
```js
const bindings = new Map();
for (const binding of [...vertex.reflection.bindings, ...pixel.reflection.bindings]) {
  const { name } = bindings.get(binding.binding) ?? binding;
  if (name !== binding.name) throw new Error(`${name} and ${binding.name} have one place`);
  bindings.set(binding.binding, binding);
}
const layout = device.createBindGroupLayout({
  entries: layoutEntries([...bindings.values()], GPUShaderStage.VERTEX | GPUShaderStage.FRAGMENT),
});
```

This works when the HLSL gives each resource its own register. Without registers, two resources can
get one place. Then translate the pixel shader with `group: 1` in the `Options`. When the stages use
one texture in two ways, see
[how to merge the entries](engine-integration.md#bind-groups-that-several-shaders-share).

## Notes

- Translate in a [worker](https://developer.mozilla.org/docs/Web/API/Web_Workers_API) when the
  shaders are large or come from users. A worker that takes too long can be stopped. For shaders
  of users also set `Options::loop_limit`, see
  [Shaders of users](engine-integration.md#shaders-of-users).
- For wave functions, ask the adapter for the feature `subgroups`. `reflection.features` lists it.
- `node test.mjs` in the folder of the example runs the module without a browser.
