// Links that hold the source. There is no server: a link is the whole shader.
const MOST = 2_000_000;

const pipe = (bytes, stream) => new Blob([bytes]).stream().pipeThrough(stream);

export async function pack(value) {
  const json = new TextEncoder().encode(JSON.stringify(value));
  const packed = await new Response(pipe(json, new CompressionStream("deflate-raw"))).arrayBuffer();
  const text = Array.from(new Uint8Array(packed), (b) => String.fromCharCode(b)).join("");
  return btoa(text).replaceAll("+", "-").replaceAll("/", "_").replaceAll("=", "");
}

export async function unpack(text) {
  const bytes = Uint8Array.from(atob(text.replaceAll("-", "+").replaceAll("_", "/")), (c) => c.charCodeAt(0));
  const parts = [];
  let size = 0;
  for await (const part of read(pipe(bytes, new DecompressionStream("deflate-raw")))) {
    size += part.length;
    // A short link can hold a text without end.
    if (size > MOST) throw new Error("The shader of this link is too long.");
    parts.push(part);
  }
  return JSON.parse(await new Blob(parts).text());
}

// Safari has no iterator on a stream.
async function* read(stream) {
  const reader = stream.getReader();
  for (let next = await reader.read(); !next.done; next = await reader.read()) yield next.value;
}

// ---- What a link may hold. Everything else in it is ignored. ----

const isObject = (value) => typeof value === "object" && value !== null && !Array.isArray(value);
const entries = (value, test) => (isObject(value) ? Object.entries(value).filter(test) : []);
const oneOf = (value, list) => (list.includes(value) ? value : undefined);

export const DIALECTS = { d3d9: "Direct3D 9", d3d11: "Direct3D 11", modern: "HLSL 2021" };
export const STAGES = ["pixel", "vertex", "compute"];
export const isName = (name) => typeof name === "string" && /^[A-Za-z_]\w{0,127}$/.test(name);
const isFile = (name) => /^[\w-]{1,60}\.(hlsl|hlsli|fx|fxh|h)$/.test(name);

export function checkOptions(value) {
  if (!isObject(value)) return {};
  const { loop_limit: limit } = value;
  const options = {
    dialect: oneOf(value.dialect, Object.keys(DIALECTS)),
    target: oneOf(value.target, ["webgpu", "naga"]),
    bounds_checks: oneOf(value.bounds_checks, [true, false]),
    loop_limit: Number.isInteger(limit) && limit > 0 && limit < 2 ** 32 ? limit : undefined,
    entry: isName(value.entry) ? value.entry : undefined,
    stage: oneOf(value.stage, STAGES),
    formats: isObject(value.formats) ? Object.fromEntries(entries(value.formats,
      ([name, format]) => isName(name) && /^[a-z0-9]{4,16}$/.test(format))) : undefined,
  };
  return Object.fromEntries(Object.entries(options).filter(([, v]) => v !== undefined));
}

export const checkValues = (value) => Object.fromEntries(entries(value, ([path, list]) =>
  path.length < 200 && path !== "__proto__" && Array.isArray(list) && list.length <= 16
  && list.every(Number.isFinite)));

export const checkFiles = (value) => Object.fromEntries(entries(value, ([name, text]) =>
  isFile(name) && typeof text === "string"));

// `{ id, files, values, options }`, with the id of an example or null for a free shader,
// or null when the address names nothing.
export async function readLink(hash) {
  const [, kind, name, rest] = /^#(e|example|s|shader)=([\w-]+)(?:&d=([\w-]+))?$/.exec(hash) ?? [];
  if (!kind) return null;
  if (kind[0] === "e" && !rest) return { id: name };
  const data = await unpack(rest ?? name).catch(() => null);
  if (!isObject(data)) throw new Error("This link is not complete, so this is an example.");
  // The form of the first page.
  const old = kind === "shader" && { files: { "shader.hlsl": data.source }, options: { ...data, formats: data.texture_formats } };
  const { files, values, options } = old || data;
  const link = {
    id: kind === "e" ? name : null, files: checkFiles(files), values: checkValues(values), options: checkOptions(options),
  };
  if (!link.id && !Object.keys(link.files).length) throw new Error("There is no shader in this link, so this is an example.");
  return link;
}
