# wgslift playground

The page at <https://largemodgames.github.io/wgslift/>. It is static: wgslift and naga
run as WebAssembly in a worker, and the WebGPU of the browser compiles and runs the
result. There is no framework, no server and no request to another host.

- `src/lib.rs`: the WebAssembly module. It gives JSON for `translate` and `entry_points`.
- `web/index.html`, `web/css/`: the page. `tokens.css` has all colors.
- `web/preview.jpg`: the picture of a link to the page, 1200 x 630.
- `web/js/main.js`: opens a shader, translates it after each change, and runs it.
- `web/js/session.js`, `share.js`, `storage.js`: an example with the changes of the
  user, the links and what the browser keeps.
- `web/js/editor.js`, `languages.js`, `seam.js`: the two editors, and which block of the
  HLSL became which block of the WGSL.
- `web/js/panels/`: the parts below the picture.
- `web/js/gpu/`: the engine. An example can have several passes, and everything binds by
  its HLSL name from the reflection.
- `web/examples/`: the gallery. `example.json` names the files, the passes and the
  controls. `tests/examples.rs` translates all of them.
- `tools/poster.mjs`: draws the recorded pictures of the gallery.
- `editor/`: makes `web/vendor/codemirror.js` and `web/fonts/` from npm packages with
  fixed versions. Both are in Git, so the page needs no Node.js to build.

A shader from a link is translated, and it runs only after a click. A shader that a user
edits has a limit for its loops, and one with a frame of more than a second stops.

## Build

```bash
rustup target add wasm32-unknown-unknown
# The version must be the one of wasm-bindgen in Cargo.lock.
cargo install wasm-bindgen-cli --version 0.2.130 --locked

cd playground
cargo build --release --locked --target wasm32-unknown-unknown
wasm-bindgen --target web --no-typescript --remove-name-section --out-dir site/pkg \
  target/wasm32-unknown-unknown/release/wgslift_playground.wasm
cp -r web/* site/
```

Then open `site/` through a local web server, such as `python -m http.server -d site`.

To change the editor or the fonts:

```bash
cd playground/editor
npm ci --ignore-scripts
npm run build
```

## Test

```bash
cargo test
node tests/graph.mjs
node test.mjs
```

`tests/graph.mjs` runs two steps of each example in one frame, with a stand-in for the
graphics device. It needs `site/pkg`, and no browser.

`test.mjs` needs Node.js 22 or later and Chrome, and no packages. It starts a headless
Chrome with a profile of its own, opens `site/` and uses the page as a visitor does:
seven window sizes, both themes, all examples, an error, the keyboard, links, an own
shader, a slow change, a lost device and a browser without WebGPU. It fails on an error
in the console, a request to another host, a text with a contrast below 4.5, and more
than 40 KB of JavaScript for the page without the engine and the editor. Set `CHROME`
when the browser is not in its usual place, and `SHOTS` to a folder for pictures of the
page. Its arguments go to Chrome:

```bash
# Without a graphics card
node test.mjs --enable-unsafe-webgpu --use-webgpu-adapter=swiftshader
```
