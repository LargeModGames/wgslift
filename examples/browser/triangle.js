// A render pipeline from a vertex and a pixel shader in HLSL.
import init, { translate } from "./pkg/wgslift_browser.js";
import { layoutEntries } from "./layout.js";

const hlsl = `
cbuffer Object : register(b0) { float4x4 transform; };
cbuffer Material : register(b1) { float4 tint; };
Texture2D<float4> image : register(t0);
SamplerState smooth_clamp : register(s0);

struct Varying {
    float4 position : SV_Position;
    float2 uv : TEXCOORD0;
};

Varying vs(uint id : SV_VertexID) {
    Varying v;
    v.uv = float2((id << 1) & 2, id & 2);
    v.position = mul(transform, float4(v.uv, 0, 1));
    return v;
}

float4 ps(Varying v) : SV_Target {
    return image.Sample(smooth_clamp, v.uv) * tint;
}`;

export async function trianglePipeline(device, format) {
  await init();
  const vertex = JSON.parse(translate(hlsl, "vertex", "vs"));
  const pixel = JSON.parse(translate(hlsl, "fragment", "ps"));

  const bindings = new Map();
  for (const binding of [...vertex.reflection.bindings, ...pixel.reflection.bindings]) {
    const { name } = bindings.get(binding.binding) ?? binding;
    if (name !== binding.name) throw new Error(`${name} and ${binding.name} have one place`);
    bindings.set(binding.binding, binding);
  }
  const layout = device.createBindGroupLayout({
    entries: layoutEntries([...bindings.values()], GPUShaderStage.VERTEX | GPUShaderStage.FRAGMENT),
  });
  const stage = ({ wgsl, reflection }) => ({
    module: device.createShaderModule({ code: wgsl }),
    entryPoint: reflection.entryPoint,
  });
  return device.createRenderPipeline({
    layout: device.createPipelineLayout({ bindGroupLayouts: [layout] }),
    vertex: stage(vertex),
    fragment: { ...stage(pixel), targets: [{ format }] },
  });
}
