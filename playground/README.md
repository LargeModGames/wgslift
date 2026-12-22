# wgslift playground

The page at <https://largemodgames.github.io/wgslift/>. It is static: wgslift and naga
run as WebAssembly, and the WebGPU of the browser compiles and runs the result. The page
has no framework, no bundler and no request to another host.

- `src/lib.rs`: `translate(settings, source)` and `examples()`, which give JSON.
- `examples/`: the shaders of the menu. The table in `src/lib.rs` names them.
- `web/app.js`: the editor, the tables, the links and the checks.
- `web/gpu.js`: the bind group layout, the resources and the preview, all from the
  reflection.

## Build

```bash
rustup target add wasm32-unknown-unknown
# The version must be the one of wasm-bindgen in Cargo.lock.
cargo install wasm-bindgen-cli --version 0.2.130 --locked

cd playground
cargo build --release --locked --target wasm32-unknown-unknown
wasm-bindgen --target web --no-typescript --remove-name-section --out-dir site/pkg \
  target/wasm32-unknown-unknown/release/wgslift_playground.wasm
cp web/* site/
```

Then open `site/` through a local web server, such as `python -m http.server -d site`.

## Test

```bash
cargo test
node test.mjs
```

`test.mjs` needs Node.js 22 or later and Chrome, and no packages. It starts a headless
Chrome with a profile of its own, opens `site/` and runs every example. It fails on an
error in the console, a request to another host, an error of the translator, naga or the
browser, an image with one color, and a buffer that the shader did not change. Then it
opens the small shaders of its list `cases` and compares what the page shows. Set
`CHROME` when the browser is not in its usual place. Its arguments go to Chrome:

```bash
# Without a graphics card
node test.mjs --enable-unsafe-webgpu --use-webgpu-adapter=swiftshader
```
