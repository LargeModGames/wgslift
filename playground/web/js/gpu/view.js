// The two shaders that the page adds: a triangle over the whole target for a pixel shader
// that comes alone, and one that shows a texture. They are the only WGSL that wgslift
// did not write.

import { vectorOf } from "./bindings.js";

export function fullScreen(inputs) {
  const fields = inputs.filter((i) => i.location !== null);
  const value = ({ semantic, wgslType }) => {
    const [n, scalar] = vectorOf(wgslType);
    if (scalar !== "f32") return `${wgslType}()`;
    const all = /^COLOR/i.test(semantic) ? "vec4f(1)"
      : /^NORMAL/i.test(semantic) ? "vec4f(clip, 1, 0)"
        : /^TANGENT/i.test(semantic) ? "vec4f(1, 0, 0, 1)"
          : /^(BINORMAL|BITANGENT)/i.test(semantic) ? "vec4f(0, 1, 0, 0)"
            : /^POSITION/i.test(semantic) ? "vec4f(clip, 0, 1)" : "vec4f(uv, 0, 1)";
    return `${all}.${"xyzw".slice(0, n)}`;
  };
  const attribute = (i) => (i.interpolation ? `@interpolate(${i.interpolation}) ` : "");
  return `struct V {
  @builtin(position) position: vec4f,
${fields.map((i) => `  @location(${i.location}) ${attribute(i)}v${i.location}: ${i.wgslType},\n`).join("")}}
@vertex fn main(@builtin(vertex_index) i: u32) -> V {
  let uv = vec2f(f32((i << 1) & 2), f32(i & 2));
  let clip = uv * vec2f(2, -2) + vec2f(-1, 1);
  var v: V;
  v.position = vec4f(clip, 0.5, 1);
${fields.map((i) => `  v.v${i.location} = ${value(i)};\n`).join("")}  return v;
}`;
}

const scalarOf = (format) =>
  (format.endsWith("uint") ? "u32" : format.endsWith("sint") ? "i32" : "f32");

const code = (view, scalar, one) => `
struct V { @builtin(position) position: vec4f, @location(0) uv: vec2f }
@group(0) @binding(0) var image: texture_${view}<${scalar}>;
fn texel(at: vec2f, size: vec2f) -> vec4f {
  let p = vec2u(clamp(at, vec2f(0), size - 1));
  return vec4f(textureLoad(image, ${{ "1d": "p.x", "2d": "p", "3d": "vec3u(p, 0)" }[view]}, 0));
}
@vertex fn vertex(@builtin(vertex_index) i: u32) -> V {
  let uv = vec2f(f32((i << 1) & 2), f32(i & 2));
  return V(vec4f(uv * vec2f(2, -2) + vec2f(-1, 1), 0, 1), uv);
}
@fragment fn fragment(v: V) -> @location(0) vec4f {
  let size = ${view === "1d" ? "vec2f(f32(textureDimensions(image)), 1)"
    : "vec2f(textureDimensions(image).xy)"};
  let at = v.uv * size - 0.5;
  let corner = floor(at);
  let f = at - corner;
  let color = mix(mix(texel(corner, size), texel(corner + vec2f(1, 0), size), f.x),
    mix(texel(corner + vec2f(0, 1), size), texel(corner + 1, size), f.x), f.y);
  return vec4f(color.${one ? "rrr" : "rgb"} / ${scalar === "f32" ? "1" : "255"}, 1);
}`;

// Draws the first slice of a texture into the middle of a target of the size `size`.
export function drawTexture(gpu, encoder, { texture, dimension, format }, target, targetFormat, size) {
  const { device } = gpu;
  const view = dimension === "1d" || dimension === "3d" ? dimension : "2d";
  const one = /^(r\d|depth)/.test(format);
  const key = `${view} ${scalarOf(format)} ${one} ${targetFormat}`;
  gpu.views ??= new Map();
  if (!gpu.views.has(key)) {
    const module = device.createShaderModule({ code: code(view, scalarOf(format), one) });
    const group = device.createBindGroupLayout({
      entries: [{ binding: 0, visibility: GPUShaderStage.FRAGMENT, texture: {
        viewDimension: view,
        sampleType: { f32: "unfilterable-float", u32: "uint", i32: "sint" }[scalarOf(format)],
      } }],
    });
    gpu.views.set(key, device.createRenderPipeline({
      layout: device.createPipelineLayout({ bindGroupLayouts: [group] }),
      vertex: { module },
      fragment: { module, targets: [{ format: targetFormat }] },
    }));
  }
  const pipeline = gpu.views.get(key);
  const pass = encoder.beginRenderPass({
    colorAttachments: [{ view: target, loadOp: "clear", storeOp: "store" }],
  });
  if (view !== "1d") {
    const scale = Math.min(size[0] / texture.width, size[1] / texture.height);
    const [w, h] = [texture.width * scale, texture.height * scale];
    pass.setViewport((size[0] - w) / 2, (size[1] - h) / 2, w, h, 0, 1);
  }
  pass.setPipeline(pipeline);
  pass.setBindGroup(0, device.createBindGroup({
    layout: pipeline.getBindGroupLayout(0),
    entries: [{ binding: 0, resource: texture.createView({
      dimension: view, aspect: format.startsWith("depth") ? "depth-only" : "all",
      baseMipLevel: 0, mipLevelCount: 1,
      ...(view === "2d" ? { baseArrayLayer: 0, arrayLayerCount: 1 } : {}),
    }) }],
  }));
  pass.draw(3);
  pass.end();
}
