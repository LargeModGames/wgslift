// Compiles a translated module with the WebGPU of this browser, and runs it with
// resources that are made from its reflection alone.

const DIMENSION = {
  D1: "1d", D2: "2d", D2Array: "2d-array", D3: "3d", Cube: "cube", CubeArray: "cube-array",
};
const SIZE = {
  D1: [256, 1, 1], D2: [512, 288, 1], D2Array: [256, 144, 4], D3: [32, 32, 32],
  Cube: [64, 64, 6], CubeArray: [64, 64, 12],
};
const SAMPLE = {
  Float: ["float", "rgba8unorm"], UnfilterableFloat: ["unfilterable-float", "rgba8unorm"],
  Sint: ["sint", "rgba8sint"], Uint: ["uint", "rgba8uint"], Depth: ["depth", "depth16unorm"],
};
const ACCESS = { Read: "read-only", Write: "write-only", ReadWrite: "read-write" };

// The canvas grows to the next size while a frame is fast.
const FRAMES = [[64, 36], [128, 72], [256, 144], [512, 288]];
const FAST = 100;
const SLOW = 1000;
const MAX_THREADS = 1 << 20;

export const nameOf = ({ name, array_index: index }) => (index === null ? name : `${name}[${index}]`);

export const kindOf = ({ kind }) =>
  typeof kind === "string" ? [kind, {}] : Object.entries(kind)[0];

// ---- Buffers ----

// The vectors and matrices of a layout, each with the offsets of its components.
export function* leaves(layout, offset, path) {
  const [kind, type] = Object.entries(layout.ty)[0];
  if (kind === "Struct") {
    for (const m of type.members) {
      yield* leaves(m.layout, offset + m.offset, path ? `${path}.${m.name}` : m.name);
    }
  } else if (kind === "Array") {
    for (let i = 0; i < type.len; i++) {
      yield* leaves(type.element, offset + i * type.stride, `${path}[${i}]`);
    }
  } else {
    const columns = type.columns ?? type.components;
    const rows = type.rows ?? 1;
    const offsets = Array.from({ length: rows * columns }, (_, i) => {
      const [row, column] = [Math.floor(i / columns), i % columns];
      if (!type.rows) return offset + 4 * column;
      return offset + (type.column_major
        ? column * type.stride + 4 * row
        : row * type.stride + 4 * column);
    });
    yield { path, scalar: type.scalar, rows, columns, matrix: kind === "Matrix", offsets };
  }
}

export function read(view, { scalar, offsets }) {
  return offsets.map((at) =>
    scalar === "Float" ? view.getFloat32(at, true)
      : scalar === "Int" ? view.getInt32(at, true) : view.getUint32(at, true));
}

function write(view, { scalar, offsets }, values) {
  offsets.forEach((at, i) => {
    if (scalar === "Float") view.setFloat32(at, values[i], true);
    else view.setInt32(at, values[i], true);
  });
}

const identity = ({ offsets, columns }) =>
  offsets.map((_, i) => (Math.floor(i / columns) === i % columns ? 1 : 0));

// What a uniform with a known name gets in each frame: the names, the text for the page,
// the values, and whether they change with the time.
const LIVE = [
  [/^(time|seconds|(total|elapsed|global|game|current)time)$/, "seconds",
    (f) => Array(4).fill(f.time), true],
  [/^(deltatime|timedelta|frametime|dt)$/, "1 / 60", () => Array(4).fill(1 / 60)],
  [/^frame(count|index|number)?$/, "the number of the frame", (f) => Array(4).fill(f.frame), true],
  [/^(resolution|viewport|(screen|viewport|render|target|output|window)size)$/, "size of the image",
    (f, n) => (n === 3 ? [...f.size, 1] : [...f.size, 1 / f.size[0], 1 / f.size[1]])],
  [/^((texel|pixel)size|(inv|inverse|rcp)resolution)$/, "1 / size of the image",
    (f) => [1 / f.size[0], 1 / f.size[1], ...f.size]],
  [/^(mouse|cursor|pointer)(pos|position)?$/, "the pointer, 0 to 1", (f) => [...f.mouse, 0, 0]],
];

function uniformField(buffer, member, leaf) {
  const name = leaf.path.split(".").pop().replace(/[^a-z0-9]/gi, "").toLowerCase()
    .replace(/^[giuf](?=time|resolution|mouse|frame)/, "");
  const [, liveText, live, moves] =
    (!leaf.matrix && LIVE.find(([names]) => names.test(name))) || [];
  const float = leaf.scalar === "Float";
  const initial = member.default
    ? read(new DataView(Uint8Array.from(member.default).buffer),
      { ...leaf, offsets: leaf.offsets.map((at) => at - member.offset) })
    : leaf.matrix ? identity(leaf)
      : leaf.offsets.map((_, i) => (float && i < 3 && !/colou?r|tint/.test(name) ? 0.5 : 1));
  // The type is in the key, so a value of the user goes when the type changes.
  const key = `${buffer}.${leaf.path}: ${leaf.scalar}${leaf.rows}x${leaf.columns}`;
  return { ...leaf, key, initial, live, liveText, moves };
}

const elements = (stride) => Math.min(1024, Math.max(1, Math.floor(65536 / stride)));

// The same numbers in each run: 0 to 99, or 0 to 0.99.
function numbers(size, stride, element) {
  const view = new DataView(new ArrayBuffer(size));
  let state = 1;
  for (let at = 0; at + stride <= size; at += stride) {
    for (const leaf of leaves(element, at, "")) {
      write(view, leaf, leaf.matrix ? identity(leaf) : leaf.offsets.map(() => {
        state = (state * 16807) % 2147483647;
        const value = state % 100;
        return leaf.scalar === "Float" ? value / 100 : leaf.scalar === "Bool" ? value % 2 : value;
      }));
    }
  }
  return view.buffer;
}

// ---- Images ----

const mix = (a, b, t) => a.map((x, i) => x + (b[i] - x) * t);
const hash = (x, y) => {
  const s = Math.sin(x * 127.1 + y * 311.7) * 43758.5453;
  return s - Math.floor(s);
};
const bump = (u, v) => {
  const [x, y] = [(u % 1) * 2 - 1, (v % 1) * 2 - 1];
  const z = Math.sqrt(Math.max(0, 0.85 - x * x - y * y));
  return z > 0 ? [x, y, z + 0.4] : [0, 0, 1];
};

// The pictures by the name of the texture: the color at (u, v) of a layer.
const PICTURES = {
  landscape(u, v, layer) {
    let color = mix([0.24, 0.44, 0.72], [0.98, 0.78, 0.55], Math.min(1, v * 1.6));
    const sun = Math.hypot((u - 0.68) * 16, (v - 0.36) * 9);
    color = mix(color, [1, 0.95, 0.8], sun < 0.9 ? 1 : 0.5 * Math.exp(0.9 - sun));
    for (let hill = 0; hill < 4; hill++) {
      const t = 2 * Math.PI * u;
      const edge = 0.5 + hill * 0.13
        + 0.06 * Math.sin(t * (hill + 1) + hill * 2) + 0.03 * Math.sin(t * (3 * hill + 4) + 1);
      if (v > edge) color = mix([0.62, 0.5, 0.55], [0.09, 0.17, 0.2], hill / 3);
    }
    // Each layer has the channels in another order.
    return [...color.slice(layer % 3), ...color.slice(0, layer % 3), 1];
  },
  noise: (u, v, layer) => [0, 1, 2, 3].map((i) =>
    hash(Math.floor(u * 256) + 57 * i, Math.floor(v * 256) + 113 * layer)),
  ramp: (u) => [u, u * u * (3 - 2 * u), Math.sqrt(u), 1],
  normals(u, v) {
    const n = bump(u * 4, v * 4);
    const length = Math.hypot(...n);
    return [...n.map((x) => (x / length) * 0.5 + 0.5), 1];
  },
  depth(u, v) {
    const near = [[0.3, 0.35, 2], [0.7, 0.3, 1.2], [0.55, 0.7, 1.6]]
      .some(([x, y, r]) => Math.hypot((u - x) * 16, (v - y) * 9) < r) || Math.abs(u - 0.13) < 0.02;
    return Array(4).fill(near ? 0.3 : 0.8);
  },
};

const pictureOf = (name, sample) =>
  sample === "Depth" ? "depth" : /normal|bump/i.test(name) ? "normals"
    : /noise|random|dither/i.test(name) ? "noise" : /ramp|lut|gradient|palette/i.test(name) ? "ramp"
      : "landscape";

const painted = new Map();
function paint(picture, [width, height, layers]) {
  const key = `${picture} ${width} ${height} ${layers}`;
  if (!painted.has(key)) {
    const texels = new Float32Array(width * height * layers * 4);
    for (let i = 0; i < width * height * layers; i++) {
      const [x, y] = [i % width, Math.floor(i / width) % height];
      const layer = Math.floor(i / width / height);
      texels.set(PICTURES[picture]((x + 0.5) / width, (y + 0.5) / height, layer), i * 4);
    }
    painted.set(key, texels);
  }
  return painted.get(key);
}

// The mip levels until a side is odd.
const levels = ([width, height]) =>
  (width % 2 || height % 2 ? 1 : 1 + levels([width / 2, height / 2]));

// The next mip level: the mean of 2 x 2 texels.
function halve(texels, width, height, layers) {
  const [w, h] = [width >> 1, height >> 1];
  const out = new Float32Array(w * h * layers * 4);
  for (let i = 0; i < out.length; i++) {
    const [c, texel] = [i % 4, i >> 2];
    const [x, y, layer] = [texel % w, Math.floor(texel / w) % h, Math.floor(texel / w / h)];
    const at = (dx, dy) => ((layer * height + 2 * y + dy) * width + 2 * x + dx) * 4 + c;
    out[i] = (texels[at(0, 0)] + texels[at(1, 0)] + texels[at(0, 1)] + texels[at(1, 1)]) / 4;
  }
  return out;
}

// RGBA texels in the bytes of a format, or null for a packed one.
function encode(format, texels) {
  const parts = /^(rgba|bgra|rg|r|depth)(8|16|32)(unorm|snorm|uint|sint|float)$/.exec(format);
  if (!parts) return null;
  const [order, bits, type] = [parts[1] === "depth" ? "r" : parts[1], +parts[2], parts[3]];
  const signed = type === "sint" || type === "snorm";
  const Numbers = type === "float" ? { 16: globalThis.Float16Array, 32: Float32Array }[bits]
    : signed ? { 8: Int8Array, 16: Int16Array, 32: Int32Array }[bits]
      : { 8: Uint8Array, 16: Uint16Array, 32: Uint32Array }[bits];
  if (!Numbers) return null;
  const scale = type === "float" ? 1 : type.endsWith("norm") ? 2 ** (bits - signed) - 1
    : signed ? 127 : 255;
  const channels = [...order].map((c) => "rgba".indexOf(c));
  const out = new Numbers((texels.length / 4) * channels.length);
  for (let i = 0; i < out.length; i++) {
    const value = texels[4 * Math.floor(i / channels.length) + channels[i % channels.length]];
    out[i] = type === "float" ? value : Math.round(value * scale);
  }
  return out;
}

// Gives the text for what the texture holds.
function upload(device, texture, picture, size) {
  let texels = paint(picture, size);
  let [width, height, layers] = size;
  for (let mipLevel = 0; mipLevel < texture.mipLevelCount; mipLevel++) {
    const data = encode(texture.format, texels);
    if (!data) return "empty";
    device.queue.writeTexture({ texture, mipLevel }, data,
      { bytesPerRow: data.byteLength / height / layers, rowsPerImage: height },
      [width, height, layers]);
    if (mipLevel + 1 < texture.mipLevelCount) texels = halve(texels, width, height, layers);
    [width, height] = [width >> 1, height >> 1];
  }
  return picture;
}

// ---- Device, module and pipeline ----

let current = null;

// The error for a browser that cannot do the check. It says nothing about the shader.
const unable = (message) => Object.assign(new Error(message), { unable: true });

// A device with these features and limits, and nothing more.
async function deviceFor({ features, limits }, onLost) {
  const key = JSON.stringify([features, limits]);
  if (current?.key === key) return current.device;
  current?.device.destroy();
  current = null;
  const adapter = await navigator.gpu.requestAdapter();
  if (!adapter) throw unable("WebGPU found no graphics adapter");
  const missing = [
    ...features.filter((name) => !adapter.features.has(name)),
    ...limits.filter((l) => adapter.limits[l.name] < l.value).map((l) => `${l.name} ${l.value}`),
  ];
  if (missing.length) throw unable(`this device does not have ${missing.join(", ")}`);
  const device = await adapter.requestDevice({
    requiredFeatures: features,
    requiredLimits: Object.fromEntries(limits.map((l) => [l.name, l.value])),
  });
  device.lost.then((info) => {
    if (current?.device !== device) return;
    current = null;
    onLost(`The browser lost the graphics device. ${info.message}`);
  });
  device.addEventListener("uncapturederror", (e) => onLost(e.error.message));
  current = { key, device };
  return device;
}

async function createModule(device, code) {
  device.pushErrorScope("validation");
  const module = device.createShaderModule({ code });
  const { messages } = await module.getCompilationInfo();
  await device.popErrorScope();
  return {
    module,
    messages: messages.map((m) => ({
      severity: m.type, line: m.lineNum, column: m.linePos,
      start: m.lineNum ? m.offset : null, length: m.length, message: m.message,
    })),
  };
}

function layoutEntry(binding, visibility) {
  const [kind, info] = kindOf(binding);
  const entry = { binding: binding.binding, visibility };
  switch (kind) {
    case "UniformBuffer":
      return { ...entry, buffer: { type: "uniform", minBindingSize: info.size } };
    case "StorageBuffer":
      return { ...entry, buffer: { type: info.writable ? "storage" : "read-only-storage" } };
    case "Counter":
      return { ...entry, buffer: { type: "storage" } };
    case "Sampler":
      return { ...entry, sampler: { type: info.comparison ? "comparison" : "filtering" } };
    case "Texture":
      return { ...entry, texture: {
        sampleType: SAMPLE[info.sample_type][0], viewDimension: DIMENSION[info.dimension],
        multisampled: info.multisampled,
      } };
    case "StorageTexture":
      return { ...entry, storageTexture: {
        access: ACCESS[info.access], format: info.format, viewDimension: DIMENSION[info.dimension],
      } };
  }
}

// `vec3<f32>` as [3, "f32"].
const vectorOf = (type) => {
  const parts = /^vec(\d)<(\w+)>$/.exec(type);
  return parts ? [+parts[1], parts[2]] : [1, type];
};

// A vertex stage for a pixel shader: one triangle over the whole target.
function fullScreen(inputs) {
  const fields = inputs.filter((i) => i.location !== null);
  const value = ({ semantic, wgsl_type }) => {
    const [n, scalar] = vectorOf(wgsl_type);
    if (scalar !== "f32") return `${wgsl_type}()`;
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
${fields.map((i) => `  @location(${i.location}) ${attribute(i)}v${i.location}: ${i.wgsl_type},\n`).join("")}}
@vertex fn main(@builtin(vertex_index) i: u32) -> V {
  let uv = vec2f(f32((i << 1) & 2), f32(i & 2));
  let clip = uv * vec2f(2, -2) + vec2f(-1, 1);
  var v: V;
  v.position = vec4f(clip, 0.5, 1);
${fields.map((i) => `  v.v${i.location} = ${value(i)};\n`).join("")}  return v;
}`;
}

function targetFormat(output) {
  const scalar = vectorOf(output.wgsl_type)[1];
  return { f32: "rgba8unorm", u32: "rgba8uint", i32: "rgba8sint" }[scalar];
}

// The limit that the targets of the preview need when it is above the default of 32.
function targetLimits(outputs) {
  const bytes = outputs.filter((o) => o.location !== null)
    .reduce((sum, o) => sum + (targetFormat(o) === "rgba8unorm" ? 8 : 4), 0);
  return bytes > 32 ? [{ name: "maxColorAttachmentBytesPerSample", value: bytes }] : [];
}

function createPipeline(device, module, layout, reflection, stage) {
  const entryPoint = reflection.entry_point;
  if (stage === "compute") {
    return device.createComputePipelineAsync({ layout, compute: { module, entryPoint } });
  }
  // The depth target is there for `SV_Depth`, and for a shader without a color.
  const depthStencil = {
    format: "depth32float", depthWriteEnabled: true, depthCompare: "always",
  };
  if (stage === "vertex") {
    let arrayStride = 0;
    const attributes = reflection.inputs.filter((i) => i.location !== null).map((input) => {
      const [n, scalar] = vectorOf(input.wgsl_type);
      const type = { f32: "float32", u32: "uint32", i32: "sint32" }[scalar];
      const offset = arrayStride;
      arrayStride += 4 * n;
      return { shaderLocation: input.location, offset, format: n > 1 ? `${type}x${n}` : type };
    });
    const buffers = attributes.length ? [{ arrayStride, attributes }] : [];
    return device.createRenderPipelineAsync({
      layout, vertex: { module, entryPoint, buffers }, depthStencil,
    });
  }
  const targets = [];
  for (const output of reflection.outputs) {
    if (output.location !== null) targets[output.location] = { format: targetFormat(output) };
  }
  return device.createRenderPipelineAsync({
    layout,
    vertex: { module: device.createShaderModule({ code: fullScreen(reflection.inputs) }) },
    fragment: { module, entryPoint, targets: Array.from(targets, (t) => t ?? null) },
    primitive: { frontFace: "cw" },
    depthStencil,
  });
}

// Compiles `wgsl` and its pipeline, and the same for `runWgsl`, the text with a loop limit
// for the preview. Gives the messages of the browser with the error of the pipeline, or
// with a program to run, or with the reason that `runWgsl` cannot run.
export async function compile({ wgsl, runWgsl, reflection, stage, onLost }) {
  const { features, limits, outputs } = reflection;
  const device = await deviceFor({
    features, limits: [...limits, ...(stage === "pixel" ? targetLimits(outputs) : [])],
  }, onLost);
  const visibility = {
    pixel: GPUShaderStage.FRAGMENT, vertex: GPUShaderStage.VERTEX, compute: GPUShaderStage.COMPUTE,
  }[stage];
  const start = performance.now();
  device.pushErrorScope("validation");
  const group = device.createBindGroupLayout({
    entries: reflection.bindings.map((b) => layoutEntry(b, visibility)),
  });
  const layout = device.createPipelineLayout({ bindGroupLayouts: [group] });
  const invalid = await device.popErrorScope();
  if (invalid) return { messages: [], error: invalid.message };

  const build = async (code) => {
    const { module, messages } = await createModule(device, code);
    if (messages.some((m) => m.severity === "error")) return { messages };
    return createPipeline(device, module, layout, reflection, stage)
      .then((pipeline) => ({ messages, pipeline }), (e) => ({ messages, error: e.message }));
  };
  const { messages, pipeline, error } = await build(wgsl);
  const milliseconds = performance.now() - start;
  if (!pipeline || stage === "vertex") return { messages, error, milliseconds };
  const run = runWgsl === wgsl ? { pipeline } : await build(runWgsl);
  if (!run.pipeline) {
    return { messages, milliseconds, refused: run.error ?? run.messages[0].message };
  }
  const program = createProgram(device, run.pipeline, group, reflection, stage);
  return { messages, milliseconds, program };
}

// ---- Run ----

// Draws a texture to a canvas of the same size.
function show(device, encoder, { texture, dimension, scalar, channels }, context) {
  const view = dimension === "D3" || dimension === "D1" ? dimension.slice(1) + "d" : "2d";
  const at = { "1d": "u32(p.x)", "2d": "vec2u(p.xy)", "3d": "vec3u(vec2u(p.xy), 0)" }[view];
  const code = `@group(0) @binding(0) var image: texture_${view}<${scalar}>;
@vertex fn vertex(@builtin(vertex_index) i: u32) -> @builtin(position) vec4f {
  return vec4f(f32((i << 1) & 2) * 2 - 1, f32(i & 2) * 2 - 1, 0, 1);
}
@fragment fn fragment(@builtin(position) p: vec4f) -> @location(0) vec4f {
  let texel = vec4f(textureLoad(image, ${at}, 0)) / ${scalar === "f32" ? "1" : "255"};
  return vec4f(texel.${channels === 1 ? "rrr" : "rgb"}, 1);
}`;
  device.shows ??= new Map();
  if (!device.shows.has(code)) {
    const module = device.createShaderModule({ code });
    device.shows.set(code, device.createRenderPipeline({
      layout: "auto",
      vertex: { module },
      fragment: { module, targets: [{ format: navigator.gpu.getPreferredCanvasFormat() }] },
    }));
  }
  const pipeline = device.shows.get(code);
  const pass = encoder.beginRenderPass({
    colorAttachments: [
      { view: context.getCurrentTexture().createView(), loadOp: "clear", storeOp: "store" },
    ],
  });
  pass.setPipeline(pipeline);
  pass.setBindGroup(0, device.createBindGroup({
    layout: pipeline.getBindGroupLayout(0),
    entries: [{
      binding: 0,
      resource: texture.createView({ dimension: view, baseArrayLayer: 0, arrayLayerCount: 1 }),
    }],
  }));
  pass.draw(3);
  pass.end();
}

function createProgram(device, pipeline, groupLayout, reflection, stage) {
  const owned = [];
  const own = (resource) => (owned.push(resource), resource);
  const uniforms = [];
  const fields = [];
  const buffers = [];
  const images = [];
  const given = [];

  const makeTexture = ({ name }, { dimension, sample_type, multisampled, format, access }) => {
    const size = SIZE[dimension];
    const storage = format !== undefined;
    const color = sample_type !== "Depth";
    const texture = own(device.createTexture({
      size,
      dimension: { D1: "1d", D3: "3d" }[dimension] ?? "2d",
      format: format ?? SAMPLE[sample_type][1],
      mipLevelCount: sample_type === "Float" && dimension !== "D1" && dimension !== "D3"
        ? levels(size) : 1,
      sampleCount: multisampled ? 4 : 1,
      usage: GPUTextureUsage.TEXTURE_BINDING | (multisampled
        ? GPUTextureUsage.RENDER_ATTACHMENT
        : GPUTextureUsage.COPY_DST | (storage ? GPUTextureUsage.STORAGE_BINDING : 0)),
    }));
    if (multisampled) {
      const scale = sample_type === "Sint" || sample_type === "Uint" ? 100 : 1;
      const encoder = device.createCommandEncoder();
      const attachment = { view: texture.createView(), storeOp: "store" };
      encoder.beginRenderPass(color
        ? { colorAttachments: [{ ...attachment, loadOp: "clear",
          clearValue: [0.3, 0.5, 0.8, 1].map((x) => x * scale) }] }
        : { colorAttachments: [], depthStencilAttachment: {
          view: attachment.view, depthLoadOp: "clear", depthStoreOp: "store",
          depthClearValue: 0.5,
        } }).end();
      device.queue.submit([encoder.finish()]);
      return [texture, "one color, 4 samples"];
    }
    if (access === "Write") return [texture, "empty"];
    return [texture, upload(device, texture, pictureOf(name, sample_type), size)];
  };

  const makeResource = (binding) => {
    const [kind, info] = kindOf(binding);
    const name = nameOf(binding);
    switch (kind) {
      case "UniformBuffer": {
        const buffer = own(device.createBuffer({
          size: info.size, usage: GPUBufferUsage.UNIFORM | GPUBufferUsage.COPY_DST,
        }));
        uniforms.push({ buffer, data: new DataView(new ArrayBuffer(info.size)), name });
        for (const member of info.members) {
          for (const leaf of leaves(member.layout, member.offset, member.name)) {
            fields.push(Object.assign(uniformField(name, member, leaf), { buffer: name }));
          }
        }
        return { buffer };
      }
      case "Counter":
      case "StorageBuffer": {
        const counter = kind === "Counter";
        const element = counter ? { size: 4, ty: { Vector: { scalar: "Uint", components: 1 } } }
          : info.element;
        const stride = counter ? 4 : info.stride;
        const count = counter ? 1 : elements(stride);
        const size = count * stride;
        const writable = counter || info.writable;
        const buffer = own(device.createBuffer({
          size,
          usage: GPUBufferUsage.STORAGE | GPUBufferUsage.COPY_DST | GPUBufferUsage.COPY_SRC,
        }));
        const counted = reflection.bindings.find((b) => nameOf(b) === name && kindOf(b)[1].stride);
        const data = counter ? new Uint32Array([elements(kindOf(counted)[1].stride)]).buffer
          : numbers(size, stride, element);
        if (writable) {
          const copy = own(device.createBuffer({
            size, usage: GPUBufferUsage.MAP_READ | GPUBufferUsage.COPY_DST,
          }));
          buffers.push({
            name: counter ? `${name} (counter)` : name, key: name, buffer, copy, size, data,
            zeros: new ArrayBuffer(size), stride, element, count,
          });
        } else {
          device.queue.writeBuffer(buffer, 0, data);
          given.push({ name, text: `buffer: ${count} elements with numbers` });
        }
        return { buffer };
      }
      case "Sampler":
        given.push({
          name, text: info.comparison ? "sampler: less or equal, linear" : "sampler: linear, repeat",
        });
        return device.createSampler({
          magFilter: "linear", minFilter: "linear", mipmapFilter: "linear",
          ...(info.comparison ? { compare: "less-equal" }
            : { addressModeU: "repeat", addressModeV: "repeat", addressModeW: "repeat" }),
        });
      default: {
        const [texture, picture] = makeTexture(binding, info);
        const size = SIZE[info.dimension].filter((n) => n > 1).join(" x ");
        given.push({ name, text: `texture: ${picture}, ${size}` });
        if (kind === "StorageTexture") {
          images.push({
            name, texture, dimension: info.dimension, size: SIZE[info.dimension],
            scalar: info.format.endsWith("uint") ? "u32" : info.format.endsWith("sint") ? "i32" : "f32",
            channels: /^r\d/.test(info.format) ? 1 : 4,
          });
        }
        return texture.createView({ dimension: DIMENSION[info.dimension] });
      }
    }
  };
  const bindGroup = device.createBindGroup({
    layout: groupLayout,
    entries: reflection.bindings.map((b) => ({ binding: b.binding, resource: makeResource(b) })),
  });

  const outputs = reflection.outputs.filter((o) => o.location !== null).map((o) => ({
    name: o.semantic, location: o.location, format: targetFormat(o), dimension: "D2", channels: 4,
    scalar: vectorOf(o.wgsl_type)[1],
  }));
  let depth = null;
  let level = -1;
  const resize = (size) => {
    [...outputs.map((o) => o.texture), depth].forEach((t) => t?.destroy());
    const create = (format, usage) => device.createTexture({
      size, format, usage: usage | GPUTextureUsage.RENDER_ATTACHMENT,
    });
    for (const output of outputs) {
      output.texture = create(output.format, GPUTextureUsage.TEXTURE_BINDING);
      output.size = size;
    }
    depth = create("depth32float", 0);
  };

  const threads = reflection.workgroup_size?.reduce((a, b) => a * b);
  const program = {
    fields,
    buffers,
    given,
    images: [...outputs, ...images],
    animated: fields.some((f) => f.moves),
    // The thread groups that fill the image, or that make at least 64 threads.
    groups: threads && (images.length
      ? images[0].size.map((n, i) => Math.ceil(n / reflection.workgroup_size[i]))
      : [Math.ceil(64 / threads), 1, 1]),
    setGroups(groups) {
      let left = Math.floor(MAX_THREADS / threads);
      program.groups = groups.map((n) => {
        const count = Math.max(1, Math.min(Math.trunc(n) || 1, left, 1024));
        left = Math.floor(left / count);
        return count;
      });
    },
    // Runs the shader once and waits for the end. `values` and `filled` hold what the
    // user chose. Gives the bytes of each writable buffer and whether the size grows.
    async frame({ time, frame, mouse, values, filled, image, context }) {
      if (stage === "pixel" && level < 0) resize(FRAMES[(level = 0)]);
      const shown = program.images[image];
      const size = stage === "pixel" ? FRAMES[level] : shown?.size.slice(0, 2) ?? [1, 1];
      const start = performance.now();
      for (const { buffer, data, name } of uniforms) {
        for (const field of fields.filter((f) => f.buffer === name)) {
          write(data, field, field.live?.({ time, frame, mouse, size }, field.offsets.length)
            ?? values.get(field.key) ?? field.initial);
        }
        device.queue.writeBuffer(buffer, 0, data);
      }
      for (const b of buffers) {
        device.queue.writeBuffer(b.buffer, 0, filled.has(b.key) ? b.data : b.zeros);
      }
      const encoder = device.createCommandEncoder();
      if (stage === "pixel") {
        const colorAttachments = [];
        for (const o of outputs) {
          colorAttachments[o.location] = {
            view: o.texture.createView(), loadOp: "clear", storeOp: "store",
          };
        }
        const pass = encoder.beginRenderPass({
          colorAttachments: Array.from(colorAttachments, (a) => a ?? null),
          depthStencilAttachment: {
            view: depth.createView(), depthLoadOp: "clear", depthClearValue: 0,
            depthStoreOp: "discard",
          },
        });
        pass.setPipeline(pipeline);
        pass.setBindGroup(0, bindGroup);
        pass.draw(3);
        pass.end();
      } else {
        const pass = encoder.beginComputePass();
        pass.setPipeline(pipeline);
        pass.setBindGroup(0, bindGroup);
        pass.dispatchWorkgroups(...program.groups);
        pass.end();
      }
      for (const b of buffers) encoder.copyBufferToBuffer(b.buffer, 0, b.copy, 0, b.size);
      if (shown) {
        const { canvas } = context;
        [canvas.width, canvas.height] = shown.size;
        show(device, encoder, shown, context);
      }
      device.queue.submit([encoder.finish()]);
      await device.queue.onSubmittedWorkDone();
      const milliseconds = performance.now() - start;
      const results = [];
      for (const b of buffers) {
        await b.copy.mapAsync(GPUMapMode.READ);
        results.push(b.copy.getMappedRange().slice(0));
        b.copy.unmap();
      }
      const grows = stage === "pixel" && level + 1 < FRAMES.length && milliseconds < FAST;
      if (grows) resize(FRAMES[++level]);
      return { results, grows, tooSlow: milliseconds > SLOW ? milliseconds : null };
    },
    configure(context) {
      context.configure({
        device, format: navigator.gpu.getPreferredCanvasFormat(), alphaMode: "opaque",
      });
    },
    destroy() {
      [...owned, ...outputs.map((o) => o.texture), depth].forEach((r) => r?.destroy());
    },
  };
  return program;
}
