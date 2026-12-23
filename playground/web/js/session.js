// The opened shader: an example with the changes of the user, or a free one.
import { load, save } from "./storage.js";
import { pack } from "./share.js";

const FREE = "shader.hlsl";
const FRAME = `cbuffer Frame : register(b0)
{
    float2 resolution;
    float time;
};
`;
export const BLANK = {
  pixel: `${FRAME}
float4 main(float4 position : SV_Position) : SV_Target
{
    float2 uv = position.xy / resolution;
    float glow = 0.06 / length(uv - float2(0.5 + 0.2 * cos(time), 0.5));
    return float4(glow * float3(1.0, 0.6, 0.3), 1);
}
`,
  compute: `${FRAME}RWTexture2D<float4> image : register(u0);

[numthreads(8, 8, 1)]
void main(uint3 id : SV_DispatchThreadID)
{
    float2 uv = (id.xy + 0.5) / resolution;
    float ring = 0.5 + 0.5 * cos(60 * length(uv - 0.5) - 2 * time);
    image[id.xy] = float4(ring * float3(0.4, 0.7, 1.0), 1);
}
`,
};

const same = (a, b) => JSON.stringify(a) === JSON.stringify(b);

const defaults = (example) => ({
  dialect: example.dialect, target: "webgpu", bounds_checks: true, loop_limit: null, formats: {},
});

// ---- Examples ----

const fetched = new Map();

async function get(url) {
  const response = await fetch(url);
  if (!response.ok) throw new Error(`${url} gives ${response.status}`);
  return response;
}

export const fetchIndex = async () => (await get("examples/index.json")).json();

async function read(id) {
  const example = await (await get(`examples/${id}/example.json`)).json();
  const texts = await Promise.all(example.files.map(async (file) =>
    [file, (await (await get(`examples/${id}/${file}`)).text()).replaceAll("\r\n", "\n")]));
  return { ...example, id, text: Object.fromEntries(texts) };
}

export function fetchExample(id) {
  if (!fetched.has(id)) {
    const example = read(id);
    fetched.set(id, example);
    example.catch(() => fetched.delete(id));
  }
  return fetched.get(id);
}

// ---- Sessions ----

// `home`: where the changes are kept, "local" or "link" (the address).
const session = (example, free, { files = {}, values = {}, options = {} } = {}, home = "local") => ({
  example, free, home, values,
  files: { ...example.text, ...files },
  options: { ...defaults(example), ...(free && { stage: "pixel" }), ...options },
  trusted: home === "local",
});

export function openExample(example, link) {
  if (!link) return session(example, false, load(`e:${example.id}`) ?? {});
  // Only files that the example has.
  const files = Object.fromEntries(Object.entries(link.files).filter(([name]) => Object.hasOwn(example.text, name)));
  return session(example, false, { ...link, files }, "link");
}

const free = (text) => ({
  version: 1, id: null, title: "Your shader", dialect: "modern", files: Object.keys(text), text,
  summary: "It stays in this browser. The page makes an input for each resource that it names.",
});

export function openFree(files, options, home) {
  return session(free(files), true, { options }, home);
}

export function openOwn() {
  const own = load("own");
  return own ? session(free({ [FREE]: BLANK[own.options?.stage] ?? BLANK.pixel }), true, own)
    : openFree({ [FREE]: BLANK.pixel });
}

export const changedFiles = ({ example, files }) =>
  Object.keys(files).filter((name) => files[name] !== example.text[name]);

const changes = (opened) => {
  const { example, files, values, options } = opened;
  const first = defaults(example);
  return {
    files: Object.fromEntries((opened.free ? Object.keys(files) : changedFiles(opened)).map((f) => [f, files[f]])),
    values,
    options: Object.fromEntries(Object.entries(options).filter(([key, value]) => !same(value, first[key]))),
  };
};

export const isChanged = (opened) => changedFiles(opened).length > 0 || Object.keys(opened.values).length > 0
  || Object.entries(defaults(opened.example)).some(([key, value]) => !same(value, opened.options[key]));

// What `Player` and `createProgram` take.
export const exampleOf = ({ example, free: own, files, options, run }) => ({
  ...example, dialect: options.dialect, formats: options.formats, text: files,
  ...(own && { passes: [{ file: example.files[0], ...run }] }),
});

export async function linkOf(opened) {
  if (!opened.free && !isChanged(opened)) return `#e=${opened.example.id}`;
  const data = await pack(changes(opened));
  return opened.free ? `#s=${data}` : `#e=${opened.example.id}&d=${data}`;
}

// A new own shader takes the place of the last one. If the user changed that, it moves to a second place.
export function makeRoom() {
  if (load("own") && isChanged(openOwn())) save("own-before", load("own"));
}

// The last own shader and the one before it change places.
export function swapOwn() {
  const own = load("own-before");
  save("own-before", null);
  makeRoom();
  save("own", own);
}

// Keeps the changes of a local session. Gives false when this browser keeps nothing.
export const keep = (opened) => (opened.free ? save("own", changes(opened))
  : save(`e:${opened.example.id}`, isChanged(opened) ? changes(opened) : null));
