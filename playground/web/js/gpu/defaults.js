// What the page gives a shader that names a resource and says nothing about it: pictures,
// numbers and a mesh. They are the same in each run.

import { cross } from "./camera.js";
import { identity, leaves, write } from "./uniforms.js";

// ---- Pictures ----

const SIZE = {
  "1d": [256, 1, 1], "2d-array": [256, 144, 4], "3d": [32, 32, 32],
  "cube": [64, 64, 6], "cube-array": [64, 64, 12],
};
const FLAT = {
  landscape: [1024, 576, 1], depth: [1024, 576, 1], noise: [256, 256, 1], normals: [512, 512, 1],
  ramp: [256, 4, 1],
};

const mix = (a, b, t) => a.map((x, i) => x + (b[i] - x) * t);
const clamp = (x) => Math.min(1, Math.max(0, x));
const smooth = (a, b, x) => { const t = clamp((x - a) / (b - a)); return t * t * (3 - 2 * t); };
const hash = (x, y) => {
  const s = Math.sin(x * 127.1 + y * 311.7) * 43758.5453;
  return s - Math.floor(s);
};
// Noise along a line: 0 to 1, with details of half the size and height in each octave.
function outline(x, seed, octaves) {
  let [sum, size] = [0, 0.5];
  for (let i = 0; i < octaves; i++, size /= 2, x *= 2) {
    const [cell, t] = [Math.floor(x), x - Math.floor(x)];
    const s = t * t * (3 - 2 * t);
    sum += size * (hash(cell, seed + i) * (1 - s) + hash(cell + 1, seed + i) * s);
  }
  return sum;
}
const bump = (u, v) => {
  const [x, y] = [(u % 1) * 2 - 1, (v % 1) * 2 - 1];
  const z = Math.sqrt(Math.max(0, 0.85 - x * x - y * y));
  return z > 0 ? [x, y, z + 0.4] : [0, 0, 1];
};

const LAKE = 0.76;
const RIDGES = [
  { at: 0.60, height: 0.42, detail: 3, octaves: 7, color: [0.60, 0.52, 0.62] },
  { at: 0.66, height: 0.34, detail: 4, octaves: 7, color: [0.42, 0.38, 0.50] },
  { at: 0.72, height: 0.24, detail: 6, octaves: 8, color: [0.24, 0.26, 0.36] },
  { at: 0.77, height: 0.16, detail: 9, octaves: 9, color: [0.10, 0.14, 0.19] },
];
const ridges = new Map();
function ridgesAt(u) {
  if (!ridges.has(u)) {
    ridges.set(u, RIDGES.map(({ at, height, detail, octaves }, i) =>
      at - height * (outline(u * detail + 7 * i, 11 * i, octaves) - 0.28)));
  }
  return ridges.get(u);
}
function shore(u, v) {
  let color = mix([0.16, 0.27, 0.46], [0.96, 0.71, 0.52], smooth(0, 0.62, v));
  const sun = Math.hypot((u - 0.66) * 16, (v - 0.33) * 9);
  color = mix(color, [1, 0.93, 0.78], sun < 0.62 ? 1 : 0.55 * Math.exp(-(sun - 0.62) * 0.8));
  const edges = ridgesAt(u);
  for (const [i, { color: rock }] of RIDGES.entries()) {
    // Mist lies at the foot of each ridge.
    if (v > edges[i]) color = mix(rock, [0.80, 0.63, 0.58], 0.5 * smooth(edges[i], LAKE + 0.02, v) * (1 - i / 4));
  }
  return color;
}

// The pictures by the name of the texture: the color at (u, v) of a layer.
const PICTURES = {
  landscape(u, v, layer) {
    let color = shore(u, v);
    if (v > LAKE) {
      const near = (v - LAKE) / (1 - LAKE);
      const wave = Math.sin(v * v * 420 + 5 * outline(u * 5, 90, 3)) * 0.012 * near;
      color = mix(shore(u, 2 * LAKE - v + wave), [0.09, 0.15, 0.24], 0.25 + 0.4 * near);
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

// The picture for a texture, and its size.
export function pictureOf(name, { dimension, sampleType }) {
  const picture = sampleType === "depth" ? "depth" : /normal|bump/i.test(name) ? "normals"
    : /noise|random|dither/i.test(name) ? "noise"
      : /ramp|lut|gradient|palette/i.test(name) ? "ramp" : "landscape";
  return { picture, size: SIZE[dimension] ?? FLAT[picture] };
}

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
export const levels = ([width, height]) =>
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

// Paints the levels of a texture. A format that the page cannot write stays empty.
export function upload(device, texture, picture, size) {
  let texels = paint(picture, size);
  let [width, height, layers] = size;
  for (let mipLevel = 0; mipLevel < texture.mipLevelCount; mipLevel++) {
    const data = encode(texture.format, texels);
    if (!data) return;
    device.queue.writeTexture({ texture, mipLevel }, data,
      { bytesPerRow: data.byteLength / height / layers, rowsPerImage: height },
      [width, height, layers]);
    if (mipLevel + 1 < texture.mipLevelCount) texels = halve(texels, width, height, layers);
    [width, height] = [width >> 1, height >> 1];
  }
}

// ---- Numbers ----

export const elements = (stride) => Math.min(1024, Math.max(1, Math.floor(65536 / stride)));

// 0 to 99, or 0 to 0.99, and the identity for a matrix.
export function numbers(count, stride, element) {
  const view = new DataView(new ArrayBuffer(count * stride));
  let state = 1;
  for (let i = 0; i < count; i++) {
    for (const leaf of leaves(element, i * stride, "")) {
      write(view, leaf, leaf.matrix ? identity(leaf) : leaf.offsets.map(() => {
        state = (state * 16807) % 2147483647;
        const value = state % 100;
        return leaf.scalar === "float" ? value / 100 : leaf.scalar === "bool" ? value % 2 : value;
      }));
    }
  }
  return view.buffer;
}

// ---- Mesh ----

const GRID = 10;
// The normal of each face, and the way to the right for one who looks at it.
const FACES = [
  [[1, 0, 0], [0, 0, 1]], [[-1, 0, 0], [0, 0, -1]], [[0, 0, 1], [-1, 0, 0]],
  [[0, 0, -1], [1, 0, 0]], [[0, 1, 0], [1, 0, 0]], [[0, -1, 0], [1, 0, 0]],
];

// A cube with round edges: the vertices of its triangles.
function* cube() {
  const [inner, radius] = [0.36, 0.14];
  // More lines of the grid lie at the edges, where the surface bends.
  const line = (i) => { const t = 2 * i / GRID - 1; return Math.sign(t) * Math.abs(t) ** 0.6 * 0.5; };
  for (const [out, right] of FACES) {
    const down = cross(out, right);
    for (let cell = 0; cell < GRID * GRID; cell++) {
      for (const [dx, dy] of [[0, 0], [1, 0], [1, 1], [0, 0], [1, 1], [0, 1]]) {
        const [i, j] = [cell % GRID + dx, Math.floor(cell / GRID) + dy];
        const p = out.map((x, k) => x * 0.5 + right[k] * line(i) + down[k] * line(j));
        const core = p.map((x) => Math.min(inner, Math.max(-inner, x)));
        const away = p.map((x, k) => x - core[k]);
        const normal = away.map((x) => x / Math.hypot(...away));
        yield {
          position: [...core.map((x, k) => x + radius * normal[k]), 1], normal: [...normal, 0],
          tangent: [...right, 1], uv: [i / GRID, j / GRID, 0, 1],
        };
      }
    }
  }
}

// The mesh of the page for the attributes `{ semantic, components, scalar }` of a shader.
export function mesh(attributes) {
  const vertices = [...cube()];
  const stride = attributes.reduce((sum, a) => sum + a.components, 0);
  const data = new Float32Array(vertices.length * stride);
  let at = 0;
  for (const vertex of vertices) {
    for (const { semantic, components, scalar } of attributes) {
      const value = scalar !== "f32" ? [0, 0, 0, 0] : /^(SV_)?POSITION/i.test(semantic) ? vertex.position
        : /^NORMAL/i.test(semantic) ? vertex.normal : /^TANGENT/i.test(semantic) ? vertex.tangent
          : /^COLOR/i.test(semantic) ? [1, 1, 1, 1] : vertex.uv;
      data.set(value.slice(0, components), at);
      at += components;
    }
  }
  return { data, count: vertices.length };
}
