// Runs the module and the layouts in Node.js, without a GPU: node test.mjs
import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import init, { translate } from "./pkg/wgslift_browser.js";
import { layoutEntries } from "./layout.js";
import { trianglePipeline } from "./triangle.js";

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

// The pipeline of two stages, with a device that gives each descriptor back.
globalThis.GPUShaderStage = { VERTEX: 1, FRAGMENT: 2 };
const device = new Proxy({}, { get: () => (descriptor) => descriptor });
const pipeline = await trianglePipeline(device, "bgra8unorm");
assert.deepEqual(pipeline.layout.bindGroupLayouts[0].entries, [
  { binding: 0, visibility: 3, buffer: { type: "uniform", minBindingSize: 64 } },
  { binding: 1, visibility: 3, buffer: { type: "uniform", minBindingSize: 16 } },
  { binding: 100, visibility: 3, texture: { sampleType: "float", viewDimension: "2d", multisampled: false } },
  { binding: 300, visibility: 3, sampler: { type: "filtering" } },
]);
const { vertex, fragment } = pipeline;
assert.match(vertex.module.code, /@group\(0\) @binding\(0\) var<uniform> Object[^]*@vertex\s+fn vs\(/);
assert.match(fragment.module.code, /@group\(0\) @binding\(1\) var<uniform> Material[^]*@fragment\s+fn ps\(/);
assert.deepEqual([vertex.entryPoint, fragment.entryPoint], ["vs", "ps"]);

// reflection.d.ts has the fields and the kinds that the module gives.
const everything = `
struct Light { float3 color; bool on; };
cbuffer Frame { row_major float2x3 turn; Light lights[2]; float gain = 2; };
Texture2D<uint> ids[2] : register(t0);
Texture2D<float> shadow : register(t2);
SamplerComparisonState compare : register(s0);
StructuredBuffer<Light> all : register(t3);
AppendStructuredBuffer<float> found : register(u0);
RWTexture2D<float> sum : register(u1);

[numthreads(512, 1, 1)]
void main(uint3 id : SV_DispatchThreadID) {
    float x = lights[id.x % 2].on * gain * turn[0].x + all[id.x].color.x + ids[1][id.xy];
    sum[id.xy] += WaveActiveSum(x) * shadow.SampleCmpLevelZero(compare, 0, 0.5);
    found.Append(x);
}`;
const inputs = "float4 main(uint i : SV_VertexID, float4 p : POSITION) : SV_Position { return p * i; }";
const all = [JSON.parse(translate(everything, "compute", "main")).reflection, reflection];
all.push(JSON.parse(translate(inputs, "vertex", "main")).reflection);
const declared = await readFile(new URL("./reflection.d.ts", import.meta.url), "utf8");
const words = ["type", "dimension", "sampleType", "samplerType", "access", "scalar", "class"];
JSON.stringify(all, (key, value) => {
  if (key && isNaN(key)) assert.match(declared, new RegExp(`\\b${key}: `));
  if (words.includes(key)) assert.ok(declared.includes(`"${value}"`), `${key} ${value}`);
  return value;
});
console.log("ok");
