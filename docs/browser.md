# Use it in a web page

wgslift has no npm package. You build a small module with
[wasm-bindgen](https://wasm-bindgen.github.io/wasm-bindgen/), which exports what your page needs.
[`examples/browser`](../examples/browser) is a complete page.

When the shaders are known before, translate them in [the build](build-scripts.md). The page then
needs no module.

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

<!-- number: wasm-size -->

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

## Notes

- Translate in a [worker](https://developer.mozilla.org/docs/Web/API/Web_Workers_API) when the
  shaders are large or come from users. A worker that takes too long can be stopped.
- For wave functions, ask the adapter for the feature `subgroups`. `reflection.features` lists it.
- `node test.mjs` in the folder of the example runs the module without a browser.
