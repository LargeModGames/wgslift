// An example and the reflections of its shaders become a program: the resources, the
// pipelines and the steps of one frame. Everything binds by its HLSL name, so no example
// has the number of a register or of a binding.

import {
  layoutEntry, nameOf, registerOf, samplerOf, texelBytes, vectorOf,
} from "./bindings.js";
import { elements, levels, mesh, numbers, pictureOf, upload } from "./defaults.js";
import { leaves, parameterOf, read, typeOf, uniformField, write } from "./uniforms.js";
import { drawTexture, fullScreen } from "./view.js";

const LOOP_LIMIT = 10_000;
const MAX_MEMORY = 256 << 20;
const MAX_THREADS = 1 << 20;
// The seconds between two steps of a simulation.
export const STEP = 1 / 60;
// The offset of a uniform binding is a multiple of this.
const SLOT = 256;
// What the memory of textures with the size of the screen is counted for.
const SCREEN = [1920, 1080];

const BLEND = {
  add: { srcFactor: "one", dstFactor: "one" },
  alpha: { srcFactor: "src-alpha", dstFactor: "one-minus-src-alpha" },
};

const listOf = (x) => (x === undefined ? [] : Array.isArray(x) ? x : [x]);
const clampSize = (size, level) => size.map((n, i) => (i < 2 ? Math.max(1, n >> level) : n));

// ---- Translation ----

const stagesOf = (pass) => (pass.compute ? [["compute", pass.compute]]
  : [["vertex", pass.vertex], ["pixel", pass.pixel]].filter(([, entry]) => entry));

// The formats of the textures that a pass can bind, by their HLSL name. `formats` are those
// that the user chose.
function formatsOf(example, pass) {
  const pairs = Object.keys(example.resources ?? {}).map((name) => [name, name])
    .concat(Object.entries(pass.bind ?? {}));
  const known = Object.fromEntries(pairs
    .map(([name, bound]) => [name, example.resources?.[bound.split(".")[0]]?.texture])
    .filter(([, format]) => format && !format.startsWith("depth")));
  return { ...example.formats, ...known };
}

// Translates the stages of a pass. The text to run has a limit for loops, because an edit
// can make one that never ends.
async function translatePass(example, pass, { translate, target, dialect, settings: shown }) {
  const stages = [];
  let locations = [];
  for (const [stage, entry] of stagesOf(pass)) {
    const settings = {
      file: pass.file, files: example.text, defines: Object.entries(pass.defines ?? {})
        .map(([name, value]) => [name, String(value)]),
      group: stages.length, locations, stage, dialect: pass.dialect ?? dialect, entry, target,
      bounds_checks: true, loop_limit: null, ...shown, texture_formats: formatsOf(example, pass),
    };
    const source = example.text[pass.file];
    const result = await translate(settings, source);
    let run = result.wgsl;
    if (run && (target !== "webgpu" || !settings.bounds_checks || /\b(loop|for|while)\b/.test(run))) {
      const loop_limit = example.loopLimit ?? LOOP_LIMIT;
      run = (await translate({ ...settings, target: "webgpu", bounds_checks: true, loop_limit }, source)).wgsl;
    }
    stages.push({ stage, entry, result, run, reflection: result.reflection });
    locations = (result.reflection?.outputs ?? []).filter((o) => o.location !== null)
      .map((o) => [o.semantic, o.location]);
  }
  return stages;
}

// ---- Resources ----

function textureOf(name, { texture: format, size, mips = 1, previous = false, dimension = "2d" }) {
  const [first, factor = 1] = listOf(size);
  const screen = first === "screen" ? factor : null;
  return {
    name, kind: "texture", format, dimension, screen, mips, double: previous, usage: 0,
    size: screen ? null : [size[0], size[1] ?? 1, size[2] ?? 1], samples: 1,
  };
}

const bufferOf = (name, { buffer: count, previous = false }) =>
  ({ name, kind: "buffer", count, stride: 0, element: null, double: previous, usage: 0 });

// The resource that the page makes for a binding that the example does not name.
function madeByPage(name, { type, ...info }) {
  const made = { name, madeByPage: true, usage: 0, double: false };
  if (type === "storage-buffer" || type === "counter") {
    const { stride = 4, element = null, writable = true } = info;
    return { ...made, kind: "buffer", count: type === "counter" ? 1 : elements(stride),
      stride, element, zeroed: writable, numbers: !writable };
  }
  const { picture, size } = pictureOf(name, info);
  const storage = type === "storage-texture";
  const flat = info.dimension === "1d" || info.dimension === "3d";
  return {
    ...made, kind: "texture", dimension: info.dimension, screen: null, size,
    format: info.format ?? { sint: "rgba8sint", uint: "rgba8uint", depth: "depth16unorm" }[info.sampleType]
      ?? "rgba8unorm",
    samples: info.multisampled ? 4 : 1,
    mips: storage || flat || info.multisampled || info.sampleType !== "float" ? 1 : levels(size),
    picture: info.access === "write-only" || info.multisampled ? null : picture,
  };
}

// `bloom.above` names the texture `bloom` and what of it.
function refer(text) {
  const [name, part = "all"] = text.split(".");
  return { name, part };
}

const bytesOf = (r) => (r.kind === "buffer" ? r.count * r.stride
  : texelBytes(r.format) * r.samples * (r.mips > 1 ? 4 / 3 : 1)
    * (r.screen ? SCREEN[0] * SCREEN[1] * r.screen ** 2 : r.size.reduce((a, b) => a * b)))
  * (r.double ? 2 : 1);

const describe = (r) => JSON.stringify(
  [r.kind, r.format, r.dimension, r.screen, r.size, r.mips, r.double, r.usage, r.count, r.stride]);

// ---- Pipelines ----

// The module and the pipeline, or the errors of the browser.
async function compile(gpu, stages, target, { bindings, targets, depth, topology, blend }) {
  const { device } = gpu;
  const [first, second] = stages;
  const visibility = {
    compute: GPUShaderStage.COMPUTE, vertex: GPUShaderStage.VERTEX, pixel: GPUShaderStage.FRAGMENT,
  };
  for (const { stage, run, result } of stages) {
    // The text that the page shows is checked too, so that a message has its line.
    device.pushErrorScope("validation");
    const { messages } = await device.createShaderModule({ code: target === "webgpu" ? result.wgsl : run }).getCompilationInfo();
    await device.popErrorScope();
    const error = messages.find((m) => m.type === "error");
    if (error) return { stage, message: error.message, line: error.lineNum || null };
  }
  device.pushErrorScope("validation");
  const layout = device.createPipelineLayout({
    bindGroupLayouts: bindings.map((list, i) => device.createBindGroupLayout({
      entries: list.map((b) => layoutEntry(b, visibility[stages[i].stage])),
    })),
  });
  const moduleOf = ({ run, reflection }) =>
    ({ module: device.createShaderModule({ code: run }), entryPoint: reflection.entryPoint });
  let created;
  if (first.stage === "compute") {
    created = device.createComputePipelineAsync({ layout, compute: moduleOf(first) });
  } else {
    const pixel = first.stage === "pixel" ? first : second;
    created = device.createRenderPipelineAsync({
      layout,
      vertex: first.stage === "vertex" ? { ...moduleOf(first), buffers: vertexBuffers(first) }
        : { module: device.createShaderModule({ code: fullScreen(first.reflection.inputs) }) },
      fragment: pixel && {
        ...moduleOf(pixel),
        targets: targets.map((format) =>
          format && { format, ...(blend ? { blend: { color: BLEND[blend], alpha: BLEND[blend] } } : {}) }),
      },
      primitive: { topology, frontFace: "cw" },
      depthStencil: depth && {
        format: depth, depthWriteEnabled: true,
        depthCompare: first.stage === "vertex" ? "less" : "always",
      },
    });
  }
  const [invalid, pipeline] = await Promise.all([
    device.popErrorScope(), created.catch((e) => ({ failed: e.message })),
  ]);
  const message = invalid?.message ?? pipeline.failed;
  return message ? { stage: stages.at(-1).stage, message, line: null } : { pipeline };
}

const attributesOf = ({ reflection }) => reflection.inputs.filter((i) => i.location !== null)
  .map(({ semantic, location, wgslType }) => {
    const [components, scalar] = vectorOf(wgslType);
    return { semantic, location, components, scalar };
  });

function vertexBuffers(stage) {
  let arrayStride = 0;
  const attributes = attributesOf(stage).map(({ location, components, scalar }) => {
    const type = { f32: "float32", u32: "uint32", i32: "sint32" }[scalar];
    const offset = arrayStride;
    arrayStride += 4 * components;
    return { shaderLocation: location, offset, format: components > 1 ? `${type}x${components}` : type };
  });
  return attributes.length ? [{ arrayStride, attributes }] : [];
}

// ---- Program ----

// Translates all passes of the example and builds the program. It never touches the
// canvas. The values that the user gave to `previous` move over. Without a device (`gpu` is
// null) it translates and checks the names, and there is no program.
export async function createProgram(gpu, example, options) {
  const { translate, target = "webgpu", format, previous = null, settings } = options;
  const dialect = options.dialect ?? example.dialect ?? "modern";
  const { features, limits } = gpu ?? { features: { has: () => true }, limits: {} };
  const problems = [];
  const report = (kind, pass, message, more = {}) =>
    problems.push({ kind, pass, message, line: null, feature: null, ...more });

  const blocks = example.passes.map((block) => ({
    once: false, simulate: false, repeat: 1, ...block,
    passes: (block.passes ?? [block]).map((pass) => ({ ...pass })),
  }));
  const passes = blocks.flatMap((block) => block.passes);
  await Promise.all(passes.map(async (pass) => {
    pass.stages = await translatePass(example, pass, { translate, target, dialect, settings });
  }));

  const resources = new Map(Object.entries(example.resources ?? {}).map(([name, spec]) =>
    [name, spec.buffer === undefined ? textureOf(name, spec) : bufferOf(name, spec)]));
  const fields = new Map();
  const texts = [];
  for (const [index, pass] of passes.entries()) {
    pass.name = pass.stages.map((s) => s.entry).join(" + ");
    for (const text of [pass.threads, pass.mips, pass.depth, pass.draw?.instances]) {
      if (typeof text === "string" && !resources.has(refer(text).name)) {
        report("example", index, `The pass names \`${text}\`, and there is no such resource.`);
      }
    }
    for (const { stage, entry, result, reflection } of pass.stages) {
      const text = { file: pass.file, entry, stage, pass: index, result, bindings: [] };
      texts.push(text);
      if (!reflection) {
        const error = result.diagnostics.find((d) => d.severity === "error");
        report("translate", index, error?.message ?? "wgslift rejects the shader",
          { line: error?.line ?? null });
        continue;
      }
      for (const feature of reflection.features.filter((f) => !features.has(f))) {
        report("feature", index, `This shader needs ${feature}, and this device does not have it.`,
          { feature });
      }
      for (const { name, value } of reflection.limits.filter((l) => limits[l.name] < l.value)) {
        report("limit", index, `This shader needs ${name} ${value}, and this device has ${limits[name]}.`);
      }
      text.bindings = reflection.bindings.map((b) =>
        bindingOf(b, { pass, index, example, resources, fields, features, report }));
    }
    bindTargets(pass, { index, resources, format, report });
  }
  // An edit can leave a buffer without a shader that reads it.
  for (const r of resources.values()) if (r.kind === "buffer") r.stride ||= 4;
  const memory = [...resources.values()].reduce((sum, r) => sum + bytesOf(r), 0);
  if (memory > MAX_MEMORY) {
    report("limit", null, `The textures and buffers need ${Math.ceil(memory / 2 ** 20)} MB, and the page allows 256 MB.`);
  }

  const pipelines = new Map();
  if (gpu && !problems.length) {
    await Promise.all(passes.map(async (pass, index) => {
      const bindings = pass.stages.map((s) => s.reflection.bindings);
      const depth = pass.depth ? resources.get(pass.depth).format
        // WebGPU checks a vertex shader alone only with something to draw to.
        : pass.ownDepth || !pass.targets.length ? "depth32float" : undefined;
      const state = {
        bindings, targets: pass.targets.map((t) => t?.format ?? null), depth, blend: pass.blend,
        topology: pass.draw?.topology ?? "triangle-list",
      };
      const key = JSON.stringify([pass.stages.map((s) => [s.run, s.result.wgsl]), state]);
      const made = previous?.pipelines.get(key) ?? await compile(gpu, pass.stages, target, state);
      if (made.pipeline) {
        pipelines.set(key, made);
        pass.pipeline = made.pipeline;
      } else {
        report("browser", index, made.message, { line: made.line, stage: made.stage });
      }
    }));
  }
  const program = !gpu || problems.length ? null
    : new Program(gpu, { example, blocks, resources, fields, pipelines, format, previous });
  return { program, passes: texts, problems };
}

// Finds what a binding gets, and gives its row for the page. The pass keeps the rest.
function bindingOf(binding, { pass, index, example, resources, fields, features, report }) {
  const { kind } = binding;
  const name = nameOf(binding);
  const row = {
    name, register: registerOf(binding), group: binding.group, binding: binding.binding,
    kind: kind.type, format: kind.format ?? null, resource: "", madeByPage: false,
  };
  if (kind.type === "uniform-buffer") {
    for (const member of kind.members) {
      for (const leaf of leaves(member.layout, member.offset, member.name)) {
        const field = uniformField(name, member, leaf);
        fields.set(`${field.path}: ${typeOf(field)}`, field);
      }
    }
    return { ...row, resource: `${kind.size} bytes` };
  }
  if (kind.type === "sampler") {
    const given = example.samplers?.[name];
    return { ...row, resource: samplerOf(name, kind, given).text, madeByPage: !given };
  }

  const counter = kind.type === "counter" ? `${name} (counter)` : name;
  const { name: known, part } = refer(pass.bind?.[name] ?? counter);
  let resource = resources.get(known);
  if (!resource && pass.bind?.[name]) {
    report("example", index, `The pass binds \`${name}\` to \`${known}\`, and there is no such resource.`);
    return row;
  }
  if (!resource) resources.set(known, (resource = madeByPage(known, kind)));
  row.madeByPage = !!resource.madeByPage;
  const buffer = kind.type === "storage-buffer" || kind.type === "counter";
  if (buffer !== (resource.kind === "buffer")) {
    report("example", index, `\`${name}\` is a ${kind.type}, and \`${known}\` is a ${resource.kind}.`);
    return row;
  }
  const writes = kind.type === "storage-texture" ? kind.access !== "read-only"
    : kind.type === "counter" || !!kind.writable;
  (pass.uses ??= []).push({ resource, part, writes });
  row.resource = pass.bind?.[name] ?? known;
  if (buffer) {
    resource.usage |= GPUBufferUsage.STORAGE;
    const stride = kind.stride ?? 4;
    if (resource.stride && resource.stride !== stride) {
      report("example", index, `An element of \`${known}\` has ${resource.stride} bytes in one pass and ${stride} bytes in \`${name}\`.`);
    }
    Object.assign(resource, { stride, element: kind.element ?? null });
    return row;
  }
  row.format = resource.format;
  if (kind.type === "storage-texture") {
    resource.usage |= GPUTextureUsage.STORAGE_BINDING;
    if (kind.format !== resource.format) {
      report("example", index, `\`${name}\` writes ${kind.format}, and \`${known}\` has the format ${resource.format}.`);
    }
  } else {
    resource.usage |= GPUTextureUsage.TEXTURE_BINDING;
    if (kind.sampleType === "float" && /32float$/.test(resource.format)
      && !features.has("float32-filterable")) {
      report("feature", index, `\`${name}\` filters ${resource.format}, and this device cannot.`,
        { feature: "float32-filterable" });
    }
  }
  return row;
}

// The textures that a pixel shader draws to: those of the example, or for a shader
// without one the screen and textures for the other outputs.
function bindTargets(pass, { index, resources, format, report }) {
  pass.targets = [];
  if (resources.has(pass.depth)) resources.get(pass.depth).usage |= GPUTextureUsage.RENDER_ATTACHMENT;
  const pixel = pass.stages.find((s) => s.stage === "pixel");
  if (!pixel?.reflection) return;
  const { outputs } = pixel.reflection;
  const given = listOf(pass.to);
  for (const { semantic, location, wgslType } of outputs) {
    if (location === null) continue;
    const scalar = vectorOf(wgslType)[1];
    if (given[location] === "screen" || (!given.length && location === 0 && scalar === "f32")) {
      pass.targets[location] = { screen: true, format };
      continue;
    }
    const { name, part } = refer(given[location] ?? semantic);
    let resource = resources.get(name);
    if (!resource && given[location]) {
      report("example", index, `The pass draws to \`${name}\`, and there is no such resource.`);
      return;
    }
    if (!resource) {
      const texture = { f32: "rgba8unorm", u32: "rgba8uint", i32: "rgba8sint" }[scalar];
      resource = { ...textureOf(name, { texture, size: "screen" }), madeByPage: true };
      resources.set(name, resource);
    }
    resource.usage |= GPUTextureUsage.RENDER_ATTACHMENT;
    pass.targets[location] = { resource, part, format: resource.format };
    (pass.uses ??= []).push({ resource, part, writes: true });
  }
  // The mesh of the page needs a depth buffer, and so does a shader that writes the depth.
  const [first] = pass.stages;
  const mesh = first.stage === "vertex" && first.reflection?.inputs.some((i) => i.location !== null);
  pass.ownDepth = !pass.depth && (outputs.some((o) => o.builtin === "frag_depth")
    || (mesh && !pass.blend && !!pass.targets[0]?.screen));
}

export class Program {
  constructor(gpu, { example, blocks, resources, fields, pipelines, format, previous }) {
    Object.assign(this, { gpu, example, blocks, pipelines, format });
    this.passes = blocks.flatMap((block) => block.passes);
    this.items = resources;
    this.size = [0, 0];
    this.version = 0;

    const given = example.parameters ?? {};
    const controls = [...fields.values()].filter((f) =>
      !f.matrix && f.offsets.length <= 4 && (!f.live || given[f.path]));
    const order = Object.keys(given);
    const place = (f) => (order.indexOf(f.path) + order.length + 1) % (order.length + 1);
    this.parameters = controls.map((f) => ({ ...parameterOf(f, given[f.path]), place: place(f) }))
      .sort((a, b) => a.place - b.place).slice(0, 64);
    this.values = new Map(this.parameters.map((p) => [p.path, p]));
    for (const p of previous?.parameters ?? []) {
      const own = this.values.get(p.path);
      if (own?.type === p.type && own.size === p.size && String(p.value) !== String(p.initial)) {
        own.value = p.value;
      }
    }

    const live = [...fields.values()].filter((f) => f.live && !this.values.has(f.path));
    this.live = [...new Set(live.map((f) => f.liveName))];
    this.stateful = blocks.some((b) => b.simulate);
    this.usesCamera = this.live.some((n) => /^(eye|camera|viewProjection)$/.test(n));
    this.usesPointer = this.live.some((n) => /^mouse/.test(n));
    this.moves = this.stateful || this.usesPointer || live.some((f) => f.moves === "time")
      || (this.usesCamera && !!example.camera?.drift);
    // It takes the mean of several frames, so a still picture gets better for some time.
    this.accumulates = this.live.includes("framesStill");
    this.blank = this.passes.every((p) => !p.compute && !p.targets.length && !p.depth);

    // What an edit keeps: everything that a pass of each frame writes.
    for (const { passes, once } of blocks) {
      for (const { uses = [] } of passes) {
        for (const u of uses) if (u.writes && !once && !u.resource.madeByPage) u.resource.kept = true;
      }
    }
    // Without a pass that draws to the screen, the page shows the first image that a pass writes.
    const drawn = this.passes.some((p) => p.targets.some((t) => t?.screen));
    this.shown = drawn ? null : this.passes.flatMap((p) => p.uses ?? [])
      .find((u) => u.writes && u.resource.kind === "texture")?.resource ?? null;

    for (const { repeat, simulate, passes } of blocks) {
      for (const pass of passes) this.prepare(pass, repeat * (simulate ? 2 : 1));
    }
    for (const r of resources.values()) {
      r.usage |= r.kind === "buffer" ? GPUBufferUsage.COPY_SRC | GPUBufferUsage.COPY_DST
        : r.samples > 1 ? GPUTextureUsage.RENDER_ATTACHMENT
          : GPUTextureUsage.TEXTURE_BINDING | (r.format.startsWith("depth") && !r.madeByPage
            ? 0 : GPUTextureUsage.COPY_DST);
      if (!r.screen) this.allocate(r);
    }
    this.clock = gpu.timestamps ? new Clock(gpu.device, blocks.length) : null;
  }

  get resources() {
    return [...this.items.values()].map((r) => ({
      name: r.name, kind: r.kind, format: r.format ?? null, count: r.count ?? null,
      size: r.kind === "buffer" ? r.count * r.stride : this.sizeOf(r), madeByPage: !!r.madeByPage,
    }));
  }

  // The buffers of a pass that the page writes: one part for each step of a frame.
  prepare(pass, repeats) {
    const { device } = this.gpu;
    pass.levels = pass.mips ? this.items.get(refer(pass.mips).name).mips : 1;
    pass.slots = repeats * pass.levels;
    pass.uniforms = [];
    pass.samplers = new Map();
    pass.cache = new Map();
    for (const { reflection } of pass.stages) {
      for (const b of reflection.bindings) {
        const name = nameOf(b);
        if (b.kind.type === "sampler") {
          pass.samplers.set(name, device.createSampler(
            samplerOf(name, b.kind, this.example.samplers?.[name]).descriptor));
        }
        if (b.kind.type !== "uniform-buffer") continue;
        const stride = Math.ceil(b.kind.size / SLOT) * SLOT;
        const size = stride * pass.slots;
        const buffer = device.createBuffer({
          size, usage: GPUBufferUsage.UNIFORM | GPUBufferUsage.COPY_DST,
        });
        const text = Object.values(this.example.text).join("\n");
        const fields = b.kind.members.flatMap((m) =>
          [...leaves(m.layout, m.offset, m.name)].map((leaf) => uniformField(name, m, leaf, text)));
        pass.uniforms.push({ name, buffer, stride, size: b.kind.size, fields, data: new ArrayBuffer(size) });
      }
    }
    const vertex = pass.stages.find((s) => s.stage === "vertex");
    const attributes = vertex ? attributesOf(vertex) : [];
    if (attributes.length) {
      const { data, count } = mesh(attributes);
      pass.mesh = device.createBuffer({
        size: data.byteLength, usage: GPUBufferUsage.VERTEX | GPUBufferUsage.COPY_DST,
      });
      device.queue.writeBuffer(pass.mesh, 0, data);
      pass.meshVertices = count;
    }
  }

  // ---- Resources ----

  sizeOf(r, level = 0) {
    const size = r.screen ? this.size.map((n) => Math.max(1, Math.round(n * r.screen))).concat(1) : r.size;
    return clampSize(size, level);
  }

  // Makes the empty textures or buffers of a resource. WebGPU fills them with zeros.
  allocate(r) {
    const { device } = this.gpu;
    r.items?.forEach((item) => item.destroy());
    const size = r.kind === "texture" && this.sizeOf(r);
    r.items = Array.from({ length: r.double ? 2 : 1 }, () => (r.kind === "buffer"
      ? device.createBuffer({ size: r.count * r.stride, usage: r.usage, label: r.name })
      : device.createTexture({
        label: r.name, size, format: r.format, usage: r.usage, sampleCount: r.samples,
        dimension: r.dimension === "1d" || r.dimension === "3d" ? r.dimension : "2d",
        mipLevelCount: Math.min(r.mips, 1 + Math.floor(Math.log2(Math.max(size[0], size[1])))),
      })));
    r.now = 0;
    r.fresh = true;
    if (r.numbers) device.queue.writeBuffer(r.items[0], 0, numbers(r.count, r.stride, r.element));
    if (r.picture) upload(device, r.items[0], r.picture, r.size);
    if (r.samples > 1) this.fill(r);
    this.passes.forEach((pass) => pass.cache.clear());
  }

  // A texture with several samples cannot get a picture: it gets one color.
  fill({ items: [item], format }) {
    const encoder = this.gpu.device.createCommandEncoder();
    const view = item.createView();
    const unit = /int$/.test(format) ? 100 : 1;
    encoder.beginRenderPass(format.startsWith("depth") ? {
      colorAttachments: [], depthStencilAttachment: {
        view, depthLoadOp: "clear", depthStoreOp: "store", depthClearValue: 0.5,
      },
    } : {
      colorAttachments: [{ view, loadOp: "clear", storeOp: "store",
        clearValue: [0.3, 0.5, 0.8, 1].map((x) => x * unit) }],
    }).end();
    this.gpu.device.queue.submit([encoder.finish()]);
  }

  // The size of the screen textures. Their contents are lost.
  resize(size) {
    if (size.every((n, i) => n === this.size[i])) return;
    this.size = size;
    for (const r of this.items.values()) if (r.screen) this.allocate(r);
    this.depth?.destroy();
    this.depth = null;
  }

  restart() {
    for (const r of this.items.values()) if (!r.madeByPage && (!r.screen || this.size[0])) this.allocate(r);
  }

  // Takes the contents of the resources that a program before this one has too.
  adopt(old) {
    for (const r of this.items.values()) {
      const other = old.items.get(r.name);
      if (!r.kept || !other?.kept || !other.items || describe(r) !== describe(other)) continue;
      if (r.kind === "texture" && r.items[0].width !== other.items[0].width) continue;
      [r.items, other.items] = [other.items, r.items];
      [r.now, r.fresh] = [other.now, false];
    }
    this.passes.forEach((pass) => pass.cache.clear());
  }

  set(path, value) {
    const parameter = this.values.get(path);
    if (!parameter) return;
    const numbers = listOf(value).map(Number);
    if (numbers.length !== parameter.size || !numbers.every(Number.isFinite)) return;
    parameter.value = parameter.size === 1 ? numbers[0] : numbers;
    this.version++;
  }

  // ---- A frame ----

  viewOf({ resource: r, part }, level, write) {
    const item = r.items[part === "previous" ? r.now ^ 1 : r.now];
    const one = { mip: level, above: level - 1, below: level + 1 }[part] ?? (write ? 0 : null);
    return item.createView({
      dimension: r.dimension, ...(one === null ? {} : { baseMipLevel: one, mipLevelCount: 1 }),
    });
  }

  groupsOf(pass, slot, level) {
    const key = `${slot} ${(pass.uses ?? []).map((u) => u.resource.now).join("")}`;
    if (!pass.cache.has(key)) {
      pass.cache.set(key, pass.stages.map(({ reflection }, i) => this.gpu.device.createBindGroup({
        layout: pass.pipeline.getBindGroupLayout(i),
        entries: reflection.bindings.map((b) =>
          ({ binding: b.binding, resource: this.bound(pass, b, slot, level) })),
      })));
    }
    return pass.cache.get(key);
  }

  bound(pass, binding, slot, level) {
    const { kind } = binding;
    const name = nameOf(binding);
    if (kind.type === "sampler") return pass.samplers.get(name);
    if (kind.type === "uniform-buffer") {
      const { buffer, stride, size } = pass.uniforms.find((u) => u.name === name);
      return { buffer, offset: slot * stride, size };
    }
    const ref = refer(pass.bind?.[name] ?? (kind.type === "counter" ? `${name} (counter)` : name));
    const resource = this.items.get(ref.name);
    if (resource.kind === "buffer") {
      return { buffer: resource.items[ref.part === "previous" ? resource.now ^ 1 : resource.now] };
    }
    return this.viewOf({ resource, part: ref.part }, level, kind.type === "storage-texture");
  }

  // The steps of a block in this frame. Each has the resources that it uses then, because
  // the two textures of a resource change places just before a pass that reads the one
  // of the step before and writes the other.
  *stepsOf(block, times, inputs) {
    const count = block.repeat * times;
    for (let iteration = 0; iteration < count; iteration++) {
      const values = !block.simulate ? { ...inputs, iteration } : {
        ...inputs, iteration, delta: STEP, time: inputs.time - STEP * (count - 1 - iteration) / block.repeat,
      };
      for (const pass of block.passes) {
        const previous = new Set((pass.uses ?? []).filter((u) => u.part === "previous").map((u) => u.resource));
        for (const { resource, part, writes } of pass.uses ?? []) {
          if (writes && part !== "previous" && previous.delete(resource)) resource.now ^= 1;
        }
        const chain = pass.mips && this.items.get(refer(pass.mips).name).items[0].mipLevelCount;
        const all = !pass.mips ? [0] : Array.from({ length: chain - 1 }, (_, i) =>
          (refer(pass.mips).part === "reverse" ? chain - 2 - i : i + 1));
        for (const level of all) {
          const slot = iteration * pass.levels + level;
          const size = this.targetSize(pass, level);
          for (const { fields, data, stride, size: bytes } of pass.uniforms) {
            const view = new DataView(data, slot * stride, bytes);
            for (const f of fields) {
              const value = this.values.has(f.path) ? listOf(this.values.get(f.path).value)
                : f.live?.({ ...values, size }, f.offsets.length) ?? f.initial;
              write(view, f, value);
            }
          }
          yield {
            pass, level, size, groups: this.groupsOf(pass, slot, level),
            views: pass.targets?.map((t) => t && !t.screen && this.viewOf(t, level, true)),
          };
        }
      }
    }
  }

  // The size of what a step writes.
  targetSize(pass, level) {
    if (!pass.compute) {
      const target = pass.targets.find(Boolean);
      if (target ? target.screen : !pass.depth) return [...this.size, 1];
      return this.sizeOf(target?.resource ?? this.items.get(pass.depth), level);
    }
    if (Array.isArray(pass.threads)) return pass.threads;
    const r = pass.threads ? this.items.get(refer(pass.threads).name)
      : pass.uses?.find((u) => u.writes && u.resource.kind === "texture")?.resource;
    if (r) return r.kind === "buffer" ? [r.count, 1, 1] : this.sizeOf(r, level);
    const threads = pass.stages[0].reflection.workgroupSize.reduce((a, b) => a * b);
    return [Math.ceil(64 / threads) * pass.stages[0].reflection.workgroupSize[0], 1, 1];
  }

  // Runs one frame and draws to `screen`, a view with the size and format of the screen.
  // `steps` is how often the passes of a simulation run. Gives a promise of the times of the
  // GPU, or null.
  render(screen, inputs, steps = 1) {
    const { device } = this.gpu;
    const encoder = device.createCommandEncoder();
    const cleared = new Set();
    for (const r of this.items.values()) if (r.zeroed) encoder.clearBuffer(r.items[0]);
    this.blocks.forEach((block, index) => {
      const outputs = block.passes.flatMap((p) => (p.uses ?? []).filter((u) => u.writes));
      if (block.once && !outputs.some((u) => u.resource.fresh)) return;
      // Compute steps that follow each other share one pass.
      const groups = [];
      for (const step of this.stepsOf(block, block.simulate ? steps : 1, inputs)) {
        if (step.pass.compute && groups.at(-1)?.[0].pass.compute) groups.at(-1).push(step);
        else groups.push([step]);
      }
      groups.forEach((group, i) => {
        const timestampWrites = this.clock?.writes(index, i === 0, i === groups.length - 1);
        if (group[0].pass.compute) {
          const pass = encoder.beginComputePass({ timestampWrites });
          group.forEach((step) => this.dispatch(pass, step));
          pass.end();
        } else {
          this.draw(encoder, group[0], screen, cleared, timestampWrites);
        }
      });
    });
    for (const r of this.items.values()) if (r.items) r.fresh = false;
    if (this.shown) {
      drawTexture(this.gpu, encoder, {
        texture: this.shown.items[this.shown.now], dimension: this.shown.dimension, format: this.shown.format,
      }, screen, this.format, this.size);
    }
    for (const { uniforms } of this.passes) {
      for (const { buffer, data } of uniforms) device.queue.writeBuffer(buffer, 0, data);
    }
    const times = this.clock?.resolve(encoder);
    device.queue.submit([encoder.finish()]);
    return times ? times() : null;
  }

  dispatch(encoder, { pass, size, groups }) {
    const { workgroupSize } = pass.stages[0].reflection;
    encoder.setPipeline(pass.pipeline);
    groups.forEach((group, i) => encoder.setBindGroup(i, group));
    let left = pass.threads ? Infinity : MAX_THREADS / workgroupSize.reduce((a, b) => a * b);
    encoder.dispatchWorkgroups(...workgroupSize.map((n, i) => {
      const count = Math.max(1, Math.min(Math.ceil((size[i] ?? 1) / n), left));
      left /= count;
      return count;
    }));
  }

  draw(encoder, { pass, level, groups, views }, screen, cleared, timestampWrites) {
    if (!pass.targets.length && !pass.ownDepth && !pass.depth) return;
    const loads = !pass.clear && (pass.draw || pass.blend || pass.mesh);
    let depthStencilAttachment;
    if (pass.depth || pass.ownDepth) {
      const texture = pass.depth ? this.items.get(pass.depth).items[0]
        : (this.depth ??= this.gpu.device.createTexture({
          size: this.size, format: "depth32float", usage: GPUTextureUsage.RENDER_ATTACHMENT,
        }));
      depthStencilAttachment = {
        view: texture.createView(), depthStoreOp: "store", depthClearValue: 1,
        depthLoadOp: cleared.has(texture) ? "load" : "clear",
      };
      cleared.add(texture);
    }
    const render = encoder.beginRenderPass({
      colorAttachments: Array.from(pass.targets, (t, i) => (t ? {
        view: t.screen ? screen : views[i], storeOp: "store",
        loadOp: loads ? "load" : "clear", clearValue: pass.clear ?? [0, 0, 0, 1],
      } : null)),
      depthStencilAttachment, timestampWrites,
    });
    render.setPipeline(pass.pipeline);
    groups.forEach((group, i) => render.setBindGroup(i, group));
    if (pass.mesh) render.setVertexBuffer(0, pass.mesh);
    const { vertices = pass.meshVertices ?? 3, instances = 1 } = pass.draw ?? {};
    render.draw(vertices, typeof instances === "string" ? this.items.get(instances).count : instances);
    render.end();
  }

  // ---- What the page shows ----

  // The values of a buffer as { kind, columns, rows }, at most 256 elements, or a texture
  // to draw as { kind, texture }. Null for a texture with several samples.
  async read(name) {
    const r = this.items.get(name);
    if (!r?.items || r.samples > 1) return null;
    const item = r.items[r.now];
    if (r.kind === "texture") return { kind: "texture", texture: { texture: item, dimension: r.dimension, format: r.format } };
    const { device } = this.gpu;
    const count = Math.min(256, r.count);
    const copy = device.createBuffer({
      size: Math.ceil(count * r.stride / 4) * 4, usage: GPUBufferUsage.MAP_READ | GPUBufferUsage.COPY_DST,
    });
    const encoder = device.createCommandEncoder();
    encoder.copyBufferToBuffer(item, 0, copy, 0, copy.size);
    device.queue.submit([encoder.finish()]);
    await copy.mapAsync(GPUMapMode.READ);
    const view = new DataView(copy.getMappedRange().slice(0));
    copy.destroy();
    const element = r.element ?? { size: 4, type: "vector", scalar: "uint", components: 1 };
    const columns = [...leaves(element, 0, "")].slice(0, 32);
    return {
      kind: "buffer", count: r.count,
      columns: columns.map((leaf) => ({ path: leaf.path, type: typeOf(leaf), size: leaf.offsets.length })),
      rows: Array.from({ length: count }, (_, i) => columns.map((leaf) =>
        read(view, { ...leaf, offsets: leaf.offsets.map((at) => at + i * r.stride) }))),
    };
  }

  destroy() {
    for (const r of this.items.values()) r.items?.forEach((item) => item.destroy());
    for (const { uniforms, mesh: buffer } of this.passes) {
      uniforms.forEach((u) => u.buffer.destroy());
      buffer?.destroy();
    }
    this.depth?.destroy();
    this.clock?.destroy();
  }
}

// The time on the GPU of each block of passes.
class Clock {
  constructor(device, blocks) {
    this.device = device;
    this.set = device.createQuerySet({ type: "timestamp", count: 2 * blocks });
    this.size = 16 * blocks;
    this.buffer = device.createBuffer({
      size: this.size, usage: GPUBufferUsage.QUERY_RESOLVE | GPUBufferUsage.COPY_SRC,
    });
    this.free = [];
  }

  writes(block, first, last) {
    if (first) (this.used ??= new Set()).add(block);
    return !first && !last ? undefined : {
      querySet: this.set,
      ...(first ? { beginningOfPassWriteIndex: 2 * block } : {}),
      ...(last ? { endOfPassWriteIndex: 2 * block + 1 } : {}),
    };
  }

  // Gives a function to call after the submit: a promise of the milliseconds of each block,
  // or null for one that did not run.
  resolve(encoder) {
    const used = this.used ?? new Set();
    this.used = null;
    const copy = this.free.pop() ?? this.device.createBuffer({
      size: this.size, usage: GPUBufferUsage.MAP_READ | GPUBufferUsage.COPY_DST,
    });
    encoder.resolveQuerySet(this.set, 0, this.set.count, this.buffer, 0);
    encoder.copyBufferToBuffer(this.buffer, 0, copy, 0, this.size);
    return () => copy.mapAsync(GPUMapMode.READ).then(() => {
      const times = new BigInt64Array(copy.getMappedRange().slice(0));
      copy.unmap();
      this.free.push(copy);
      return Array.from({ length: times.length / 2 }, (_, i) =>
        (used.has(i) ? Math.max(0, Number(times[2 * i + 1] - times[2 * i]) / 1e6) : null));
    }, () => null);
  }

  destroy() {
    this.set.destroy();
    this.buffer.destroy();
    this.free.forEach((copy) => copy.destroy());
  }
}
