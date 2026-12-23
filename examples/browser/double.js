// Doubles numbers with a compute shader in HLSL.
import init, { translate } from "./pkg/wgslift_browser.js";
import { layoutEntries } from "./layout.js";

const hlsl = `
RWStructuredBuffer<float> values : register(u0);

[numthreads(64, 1, 1)]
void main(uint3 id : SV_DispatchThreadID) {
    values[id.x] *= 2;
}`;

export async function double(device, numbers) {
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

  const { STORAGE, COPY_SRC, COPY_DST, MAP_READ } = GPUBufferUsage;
  const data = new Float32Array(numbers);
  const size = data.byteLength;
  const values = device.createBuffer({ size, usage: STORAGE | COPY_SRC | COPY_DST });
  const copy = device.createBuffer({ size, usage: COPY_DST | MAP_READ });
  device.queue.writeBuffer(values, 0, data);

  const [{ binding }] = reflection.bindings;
  const group = device.createBindGroup({
    layout,
    entries: [{ binding, resource: { buffer: values } }],
  });
  const encoder = device.createCommandEncoder();
  const pass = encoder.beginComputePass();
  pass.setPipeline(pipeline);
  pass.setBindGroup(0, group);
  pass.dispatchWorkgroups(Math.ceil(data.length / reflection.workgroupSize[0]));
  pass.end();
  encoder.copyBufferToBuffer(values, 0, copy, 0, size);
  device.queue.submit([encoder.finish()]);

  await copy.mapAsync(GPUMapMode.READ);
  return new Float32Array(copy.getMappedRange().slice(0));
}
