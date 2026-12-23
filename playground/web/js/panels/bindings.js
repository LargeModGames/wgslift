import { $, count, element } from "../dom.js";
import { numbers, table } from "./values.js";

const box = $("panel-bindings");

const FORMATS = `rgba8unorm rgba8snorm rgba8uint rgba8sint bgra8unorm rgba16float rgba16uint rgba16sint
  rgba16unorm rgba16snorm rgba32float rgba32uint rgba32sint rg32float rg32uint rg32sint r32float r32uint
  r32sint rg16float rg16unorm rg16snorm rg16uint rg16sint r16float r16unorm r16snorm r16uint r16sint
  rg8unorm rg8snorm rg8uint rg8sint r8unorm r8snorm r8uint r8sint rgb10a2unorm rgb10a2uint
  rg11b10ufloat`.split(/\s+/);
export const numberKind = (format) => /[us]int$/.exec(format)?.[0] ?? "float";

const nameOf = ({ name, arrayIndex }) => (Number.isInteger(arrayIndex) ? `${name}[${arrayIndex}]` : name);
const registerName = (r) => (r ? `${r.class}${r.index}${r.space ? `, space${r.space}` : ""}` : "");

function kindText({ type, ...kind }) {
  const dimension = kind.dimension?.replace("-", " ").replace(/(\d)d/, "$1D");
  switch (type) {
    case "uniform-buffer": return `uniform buffer, ${kind.size} bytes`;
    case "storage-buffer":
      return `storage buffer, ${kind.writable ? "read and write" : "read"}, ${kind.stride} byte elements`;
    case "counter": return "counter of the buffer";
    case "texture":
      return `${dimension} texture${kind.multisampled ? ", multisampled" : ""}, ${kind.sampleType.replace("-", " ")}`;
    case "storage-texture": return `${dimension} storage texture, ${kind.access.replace("-", " ")}`;
    case "sampler": return kind.samplerType === "comparison" ? "comparison sampler" : "sampler";
    default: return type;
  }
}

function typeName(layout) {
  const lengths = [];
  for (; layout.type === "array"; layout = layout.element) lengths.push(`[${layout.len}]`);
  const { type, scalar } = layout;
  const name = type === "struct" ? layout.name
    : type === "matrix" ? `${layout.columnMajor ? "column_major" : "row_major"} ${scalar}${layout.rows}x${layout.columns}`
      : scalar + (layout.components > 1 ? layout.components : "");
  return name + lengths.join("");
}

// One row for each member, and for those of the structs in it.
function* members(list, prefix = "", base = 0) {
  for (const m of list) {
    const path = prefix + m.name;
    yield [path, typeName(m.layout), base + m.offset, m.layout.size, registerName(m.register)];
    let { layout } = m;
    let index = "";
    for (; layout.type === "array"; layout = layout.element) index += "[0]";
    if (layout.type === "struct") yield* members(layout.members, `${path}${index}.`, base + m.offset);
  }
}

function memberTable(kind) {
  const list = kind.members ?? kind.element?.members;
  if (!list?.length) return [];
  const rows = [...members(list)];
  const used = rows.some((r) => r[4]) ? 5 : 4;
  return [element("details", {}, element("summary", { textContent: count(list.length, "member") }),
    element("div", { className: "scroll" }, table(["name", "type", "offset", "size", "register"].slice(0, used),
      rows.map((r) => r.slice(0, used)))))];
}

let shown = "";
let views = [];

// `actions`: light(name or null), format(name, format) or null, json(), refresh().
export function showBindings(pass, actions) {
  const reflection = pass?.result.reflection;
  if (!reflection) {
    shown = "";
    views = [];
    box.replaceChildren(element("p", { className: "hint", textContent: "There is no WGSL, so there are no bindings." }));
    return;
  }
  const now = JSON.stringify([reflection, pass.bindings, !!actions.format]);
  if (now === shown) return;
  shown = now;
  views = [];
  const open = new Set([...box.querySelectorAll("details[open]")].map((d) => d.parentNode.dataset.name + d.className));
  const bound = new Map((pass.bindings ?? []).map((b) => [`${b.group} ${b.binding}`, b]));

  const rows = reflection.bindings.map((binding) => {
    const { kind, register, group, binding: number } = binding;
    const name = nameOf(binding);
    const given = bound.get(`${group} ${number}`) ?? {};
    const texture = kind.type === "texture" || kind.type === "storage-texture";
    const resource = given.resource;
    let view = element("span", { className: "none", ariaHidden: "true",
      textContent: { "uniform-buffer": "cbuffer", sampler: "sampler" }[kind.type] ?? "buffer" });
    if (texture) {
      view = element("canvas", { width: 160, height: 90 });
      if (resource) views.push([resource.split(".")[0], view]);
    }
    const text = element("p", { textContent: kindText(kind) });
    const format = kind.format ?? given.format;
    if (kind.format && actions.format) {
      const menu = element("select", { ariaLabel: `Format of ${name}` }, ...FORMATS
        .filter((f) => numberKind(f) === numberKind(kind.format))
        .map((f) => element("option", { textContent: f, selected: f === kind.format })));
      menu.onchange = () => actions.format(binding.name, menu.value);
      text.append(", ", menu);
    } else if (format) {
      text.append(`, ${format}`);
    }
    if (kind.type === "sampler") text.append(`, ${resource}`);
    else if (kind.type !== "uniform-buffer" && resource && resource !== name) text.append(`. Bound: ${resource}`);
    if (given.madeByPage) text.append(". Made by the page");
    const values = [];
    if (kind.type === "storage-buffer" && resource) {
      values.push(element("details", { className: "numbers", ontoggle: actions.refresh },
        element("summary", { textContent: "Numbers" }), element("div", { className: "scroll" })));
      views.push([resource.split(".")[0], values[0]]);
    }
    const row = element("div", { className: "binding" }, view, element("div", {},
      element("div", { className: "names mono" }, element("b", { textContent: name }),
        element("span", { textContent: registerName(register) }),
        element("span", { textContent: `@group(${group}) @binding(${number})` })), text), ...memberTable(kind), ...values);
    row.dataset.name = name;
    for (const d of row.querySelectorAll("details")) d.open = open.has(name + d.className);
    row.addEventListener("pointerenter", () => {
      row.classList.add("lit");
      actions.light(binding.name);
    });
    row.addEventListener("pointerleave", () => {
      row.classList.remove("lit");
      actions.light(null);
    });
    return row;
  });

  const io = (title, list) => (list.length ? [element("h2", { textContent: title }),
    element("div", { className: "scroll" }, table(["name", "semantic", "WGSL", "type"], list.map((i) => [
      i.name, i.semantic, Number.isInteger(i.location) ? `@location(${i.location})` : `@builtin(${i.builtin})`,
      [i.wgslType, i.interpolation].filter(Boolean).join(", "),
    ])))] : []);
  // The page shows the first target. The others have only this view.
  const targets = pass.stage !== "pixel" ? [] : reflection.outputs.filter((o) => o.location > 0).map((o) => {
    const view = element("canvas", { width: 160, height: 90 });
    views.push([o.semantic, view]);
    return element("div", { className: "binding" }, view,
      element("div", {}, element("b", { className: "mono", textContent: o.semantic })));
  });
  const needs = [
    ...(reflection.workgroupSize ? [`Workgroup of ${reflection.workgroupSize.join(" x ")}.`] : []),
    ...reflection.features.map((f) => `Needs the feature ${f}.`),
    ...reflection.limits.map((l) => `Needs ${l.name} of ${l.value}.`),
    ...(reflection.features.length || reflection.limits.length ? []
      : ["The default features and limits of WebGPU are enough."]),
  ];
  const json = element("button", { type: "button", textContent: "Copy the reflection as JSON", className: "json" });
  json.onclick = () => actions.json(json, JSON.stringify(reflection, null, 2));
  box.replaceChildren(
    ...(rows.length ? rows : [element("p", { className: "hint", textContent: "This entry point has no bindings." })]),
    ...io("Inputs", reflection.inputs), ...io("Outputs", reflection.outputs), ...targets,
    element("h2", { textContent: "Device" }), element("p", { className: "dim", textContent: needs.join(" ") }), json,
  );
}

// Shows what the textures and the open buffers hold now.
export async function refreshViews(read) {
  for (const [resource, view] of views) {
    if (box.hidden || !view.isConnected) return;
    if (view.open === false) continue;
    const result = await read(resource).catch(() => null);
    if (result?.kind === "buffer") {
      const text = JSON.stringify(result.rows);
      if (view.dataset.text !== text) view.lastElementChild.replaceChildren(...numbers(result));
      view.dataset.text = text;
    }
    if (result?.kind !== "texture") continue;
    const context = view.getContext("2d");
    const { width, height } = view;
    const scale = Math.min(width / result.image.width, height / result.image.height);
    const [w, h] = [result.image.width * scale, Math.max(8, result.image.height * scale)];
    context.clearRect(0, 0, width, height);
    context.drawImage(result.image, (width - w) / 2, (height - h) / 2, w, h);
    result.image.close();
  }
}
