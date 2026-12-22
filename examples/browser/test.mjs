// Runs the module and the layout in Node.js, without a GPU: node test.mjs
import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import init, { translate } from "./pkg/wgslift_browser.js";
import { layoutEntries } from "./layout.js";

const wasm = new URL("./pkg/wgslift_browser_bg.wasm", import.meta.url);
await init({ module_or_path: await readFile(wasm) });

const hlsl = `
cbuffer Settings : register(b0) { float4 tint; };
Texture2D<float4> image : register(t0);
SamplerState smooth_clamp : register(s0);
StructuredBuffer<float> weights : register(t1);
RWTexture2D<unorm float4> result : register(u0);

[numthreads(8, 8, 1)]
void main(uint3 id : SV_DispatchThreadID) {
    float4 color = image.SampleLevel(smooth_clamp, id.xy / 64.0, 0);
    result[id.xy] = color * tint * weights[id.x % 8];
}`;
const { wgsl, reflection } = JSON.parse(translate(hlsl, "compute", "main"));
assert.match(wgsl, /@compute @workgroup_size\(8, 8, 1\)/);
assert.deepEqual(reflection.workgroupSize, [8, 8, 1]);
const entries = layoutEntries(reflection.bindings, 4);
const find = (key) => entries.filter((entry) => entry[key]).map((entry) => entry[key]);
assert.deepEqual(find("buffer"), [
  { type: "uniform", minBindingSize: 16 },
  { type: "read-only-storage" },
]);
assert.deepEqual(find("texture"), [
  { sampleType: "float", viewDimension: "2d", multisampled: false },
]);
assert.deepEqual(find("sampler"), [{ type: "filtering" }]);
assert.equal(find("storageTexture")[0].access, "write-only");
assert.throws(() => translate("float4 main() : SV_Target { return x; }", "fragment", "main"));
console.log("ok");
