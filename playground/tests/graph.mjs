// node tests/graph.mjs
//
// Runs one frame with two simulation steps of every example. It needs site/pkg and no
// graphics card: the device here only keeps the rule that no pass writes to a part of a
// texture and uses the same part in another way. Browsers reject such a frame, and only a
// slow computer or a seek has two steps in one.
import assert from "node:assert";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import test from "node:test";
import { pathToFileURL } from "node:url";

Object.assign(globalThis, {
  GPUShaderStage: { VERTEX: 1, FRAGMENT: 2, COMPUTE: 4 },
  GPUBufferUsage: {
    MAP_READ: 1, COPY_SRC: 4, COPY_DST: 8, VERTEX: 32, UNIFORM: 64, STORAGE: 128, QUERY_RESOLVE: 512,
  },
  GPUTextureUsage: {
    COPY_SRC: 1, COPY_DST: 2, TEXTURE_BINDING: 4, STORAGE_BINDING: 8, RENDER_ATTACHMENT: 16,
  },
});

const root = join(import.meta.dirname, "..");
const load = (path) => import(pathToFileURL(join(root, path)));
const { createProgram } = await load("web/js/gpu/graph.js");
const { Camera, cross } = await load("web/js/gpu/camera.js");
const { mesh } = await load("web/js/gpu/defaults.js");
const module = await load("site/pkg/wgslift_playground.js");
await module.default({ module_or_path: readFileSync(join(root, "site/pkg/wgslift_playground_bg.wasm")) });
const translate = async (settings, source) => JSON.parse(module.translate(JSON.stringify(settings), source));

// Stands for everything that the test does not look at.
const nothing = new Proxy(() => {}, {
  get: (_, key) => (key === "then" ? undefined : key === Symbol.toPrimitive ? () => 0 : nothing),
  apply: () => nothing,
});
const withDefaults = (own) => new Proxy(own, { get: (_, key) => (key in own ? own[key] : nothing[key]) });

const overlap = (a, b) => a.texture === b.texture
  && a.level < b.level + b.levels && b.level < a.level + a.levels;

function fakeDevice(used) {
  const pass = (written) => {
    const groups = [];
    const check = () => {
      const bound = groups.flat();
      const writes = [...written, ...bound.filter((b) => b.writes)];
      used.push(writes);
      for (const w of writes) {
        for (const other of [...written, ...bound]) {
          assert(w === other || !overlap(w, other), `a pass writes to \`${w.texture.label}\` and uses it too`);
        }
      }
    };
    return withDefaults({
      setBindGroup: (i, group) => { groups[i] = group; }, draw: check, dispatchWorkgroups: check,
    });
  };
  const pipeline = async ({ layout }) => ({ getBindGroupLayout: (i) => layout[i] });
  return withDefaults({
    pushErrorScope() {},
    popErrorScope: async () => null,
    createShaderModule: () => ({ getCompilationInfo: async () => ({ messages: [] }) }),
    createBindGroupLayout: ({ entries }) => entries,
    createPipelineLayout: ({ bindGroupLayouts }) => bindGroupLayouts,
    createComputePipelineAsync: pipeline,
    createRenderPipelineAsync: pipeline,
    createTexture({ label, size: [width, height = 1], mipLevelCount = 1 }) {
      const texture = { label, width, height, mipLevelCount, destroy() {} };
      texture.createView = ({ baseMipLevel: level = 0, mipLevelCount: levels = mipLevelCount - level } = {}) =>
        ({ texture, level, levels });
      return texture;
    },
    createBindGroup: ({ layout, entries }) => (Array.isArray(layout) ? entries : [])
      .filter(({ resource }) => resource.texture)
      .map(({ binding, resource }) => {
        const { storageTexture } = layout.find((l) => l.binding === binding);
        return { ...resource, writes: !!storageTexture && storageTexture.access !== "read-only" };
      }),
    createCommandEncoder: () => withDefaults({
      beginComputePass: () => pass([]),
      beginRenderPass: ({ colorAttachments, depthStencilAttachment: depth }) =>
        pass([...colorAttachments, depth].filter((a) => a?.view.texture).map((a) => a.view)),
    }),
  });
}

for (const { id } of JSON.parse(readFileSync(join(root, "web/examples/index.json"), "utf8"))) {
  if (id === "errors") continue;
  test(id, async () => {
    const read = (file) => readFileSync(join(root, "web/examples", id, file), "utf8").replaceAll("\r\n", "\n");
    const example = JSON.parse(read("example.json"));
    example.text = Object.fromEntries(example.files.map((file) => [file, read(file)]));
    const used = [];
    const gpu = {
      device: fakeDevice(used), features: { has: () => true }, limits: {}, timestamps: false,
    };
    const { program, problems } = await createProgram(gpu, example, { translate, format: "bgra8unorm" });
    assert.deepEqual(problems, []);
    program.resize([960, 540]);
    program.render({}, {
      time: 1, delta: 1 / 30, frame: 0, framesStill: 0, mouse: [0.5, 0.5], mouseDown: 0,
      camera: new Camera(example.camera).view(1, 16 / 9),
    }, 2);
    assert(used.length >= program.passes.length, "every pass runs");
  });
}

test("the mesh of the page", () => {
  const all = ["POSITION", "NORMAL", "TANGENT", "TEXCOORD"].map((semantic) => ({ semantic, components: 4, scalar: "f32" }));
  const { data, count } = mesh(all);
  const vertices = Array.from({ length: count }, (_, i) => [0, 4, 8, 12].map((at) => [...data.slice(i * 16 + at, i * 16 + at + 4)]));
  const dot = (a, b) => a.slice(0, 3).reduce((sum, x, i) => sum + x * b[i], 0);
  const minus = (a, b) => a.slice(0, 3).map((x, i) => x - b[i]);
  for (let i = 0; i < count; i += 3) {
    const [a, b, c] = vertices.slice(i, i + 3);
    assert(dot(cross(minus(b[0], a[0]), minus(c[0], a[0])), a[1]) > 0, "a triangle shows its front");
  }
  for (const [p, n, t, uv] of vertices) {
    const down = cross(n, t).map((x) => x * t[3]);
    assert(dot(p, t) * (uv[0] - 0.5) >= -1e-6, "u goes along the tangent");
    assert(dot(p, down) * (uv[1] - 0.5) >= -1e-6, "v goes along the bitangent");
    if (Math.abs(n[1]) < 1e-3) assert(p[1] * (0.5 - uv[1]) >= -1e-6, "a picture on a side stands upright");
  }
});
