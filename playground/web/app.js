import { compile, kindOf, leaves, nameOf, read } from "./gpu.js";

const $ = (id) => document.getElementById(id);
const LOOP_LIMIT = 10_000;
const LINE = 20;

const element = (tag, props = {}, ...children) => {
  const node = Object.assign(document.createElement(tag), props);
  node.append(...children);
  return node;
};

// ---- The translator ----

let translator;
let loads = 0;
// A trap can leave the memory of the module broken, so a new load gets a new one.
async function loadTranslator() {
  translator = await import(`./pkg/wgslift_playground.js?${loads++}`);
  await translator.default();
}

// The format of each `RWTexture` that the user chose.
let formats = {};

function settings() {
  const limit = $("loop-limit").valueAsNumber;
  return {
    stage: $("stage").value,
    dialect: $("dialect").value,
    entry: $("entry").value.trim(),
    target: $("target").value,
    bounds_checks: $("bounds-checks").checked,
    loop_limit: Number.isNaN(limit) ? null : Math.min(Math.max(Math.trunc(limit), 1), 2 ** 32 - 1),
    texture_formats: formats,
  };
}

const translate = (options) =>
  JSON.parse(translator.translate(JSON.stringify(options), $("source").value));

// ---- Code ----

const TOKEN = /(\/\/[^\n]*|\/\*[\s\S]*?(?:\*\/|(?![\s\S])))|(@?\b[a-z_]\w*|^[ \t]*#[ \t]*\w+)|(\b0x[\da-f]+\w*|(?:\b\d+\.?\d*|\.\d+)(?:e[+-]?\d+)?\w*)/gim;
const KEYWORD = /^(@\w+|\s*#.*|if|else|for|while|do|switch|case|default|break|continue|return|discard|struct|class|enum|namespace|typedef|using|template|static|const|uniform|groupshared|inout|in|out|cbuffer|tbuffer|register|packoffset|row_major|column_major|nointerpolation|noperspective|linear|centroid|precise|true|false|this|fn|let|var|loop|continuing|enable|diagnostic|alias)$/;
const TYPE = /^(void|dword|[iuf]32|f16|vec[234]|mat\dx\d|array|atomic|vector|matrix|(bool|int|uint|half|float|double|min\d\d\w+)([1-4](x[1-4])?)?|(RW|Append|Consume)?(Texture|Structured|ByteAddress)\w+|(RW)?Buffer|ConstantBuffer|Sampler\w+|sampler\w*|texture_\w+)$/;

const html = (text) => text.replace(/[&<]/g, (c) => (c === "&" ? "&amp;" : "&lt;"));

function highlight(text) {
  let out = "";
  let end = 0;
  for (const match of text.matchAll(TOKEN)) {
    const [token, comment, word] = match;
    const name = comment ? "c" : !word ? "n"
      : KEYWORD.test(word) ? "k" : TYPE.test(word) ? "t" : "";
    if (!name) continue;
    out += `${html(text.slice(end, match.index))}<i class="${name}">${html(token)}</i>`;
    end = match.index + token.length;
  }
  return out + html(text.slice(end));
}

// Shows `text` with line numbers. `marks` are messages with a line and a severity.
function showCode(box, text, marks = []) {
  const severities = new Map();
  for (const { line, severity } of marks) {
    if (severities.get(line) !== "error") severities.set(line, severity);
  }
  const lines = Array.from({ length: text.split("\n").length }, (_, i) => {
    const severity = severities.get(i + 1);
    return severity ? `<b class="${severity}">${i + 1}</b>` : `${i + 1}\n`;
  });
  box.querySelector(".gutter").innerHTML = text && lines.join("");
  // The last line of a `pre` needs a character to have a height.
  box.querySelector(".text").innerHTML = text && `${highlight(text)}\n`;
}

const isPlaced = (d) => d.start !== null && d.start !== undefined;
const physicalLine = (text, start) => text.slice(0, start).split("\n").length;

function showMarks(text, diagnostics) {
  let out = "";
  let end = 0;
  for (const d of diagnostics.filter(isPlaced).sort((a, b) => a.start - b.start)) {
    if (d.start < end) continue;
    const marked = text.slice(d.start, d.start + d.length);
    out += `${html(text.slice(end, d.start))}<mark class="${d.severity}">${
      html(marked) || " "}</mark>`;
    end = d.start + d.length;
  }
  $("editor").querySelector(".marks").innerHTML = `${out}${html(text.slice(end))}\n`;
}

function scrollToLine(box, line) {
  box.scrollTo({ top: (line - 1) * LINE - box.clientHeight / 3, left: 0 });
  box.scrollIntoView({ block: "nearest" });
}

function selectSource({ start, length }) {
  const source = $("source");
  source.focus({ preventScroll: true });
  source.setSelectionRange(start, start + length);
  scrollToLine($("editor"), physicalLine(source.value, start));
}

function selectOutput({ start, length, line }) {
  const pre = $("output").querySelector(".text");
  const walker = document.createTreeWalker(pre, NodeFilter.SHOW_TEXT);
  const range = document.createRange();
  let at = 0;
  for (let node = walker.nextNode(); node; node = walker.nextNode()) {
    const next = at + node.length;
    if (at <= start && start < next) range.setStart(node, start - at);
    if (at <= start + length && start + length <= next) {
      range.setEnd(node, start + length - at);
      break;
    }
    at = next;
  }
  getSelection().removeAllRanges();
  getSelection().addRange(range);
  scrollToLine($("output"), line);
}

// One row for each message. `select` goes to its place.
function showMessages(list, messages, select) {
  list.replaceChildren(...messages.map((m) => {
    if (m.rendered && !isPlaced(m)) {
      return element("li", {}, element("pre", { textContent: m.rendered }));
    }
    const place = m.line ? ` ${m.line}:${m.column}` : "";
    const row = isPlaced(m)
      ? element("button", { type: "button", onclick: () => select(m) })
      : element("div", { className: "plain" });
    row.append(element("b", { className: m.severity, textContent: m.severity + place }),
      element("span", { textContent: m.message }));
    return element("li", {}, row);
  }));
}

// ---- Checks ----

function check(name, state, text) {
  const box = $(`check-${name}`);
  box.dataset.state = state;
  const dd = box.querySelector("dd");
  if (dd.textContent !== text) dd.textContent = text;
}

const count = (n, word) => `${n} ${word}${n === 1 ? "" : "s"}`;

// ---- Reflection ----

const FORMATS = `rgba8unorm rgba8snorm rgba8uint rgba8sint bgra8unorm rgba16float rgba16uint
  rgba16sint rgba16unorm rgba16snorm rgba32float rgba32uint rgba32sint rg32float rg32uint rg32sint
  r32float r32uint r32sint rg16float rg16unorm rg16snorm rg16uint rg16sint r16float r16unorm
  r16snorm r16uint r16sint rg8unorm rg8snorm rg8uint rg8sint r8unorm r8snorm r8uint r8sint
  rgb10a2unorm rgb10a2uint rg11b10ufloat`.split(/\s+/);

const numberKind = (format) => /[us]int$/.exec(format)?.[0] ?? "float";

// The type in nested arrays, and their lengths as in HLSL: the outer one first.
function elementOf(ty) {
  const lengths = [];
  for (; ty.Array; ty = ty.Array.element.ty) lengths.push(ty.Array.len);
  return [ty, lengths];
}

function typeName({ ty }) {
  const [kind, type] = Object.entries(ty)[0];
  const scalar = type.scalar?.toLowerCase();
  if (kind === "Vector") return scalar + (type.components > 1 ? type.components : "");
  if (kind === "Matrix") {
    const order = type.column_major ? "column_major" : "row_major";
    return `${order} ${scalar}${type.rows}x${type.columns}`;
  }
  if (kind === "Struct") return type.name;
  const [inner, lengths] = elementOf(ty);
  return typeName({ ty: inner }) + lengths.map((n) => `[${n}]`).join("");
}

const registerName = (r) =>
  (r ? `${r.class}${r.index}${r.space ? `, space${r.space}` : ""}` : "");

function kindText(binding) {
  const [kind, info] = kindOf(binding);
  const dimension = info.dimension?.replace(/^D(\d)/, "$1D").replace(/Array$/, " array");
  switch (kind) {
    case "UniformBuffer": return `uniform buffer, ${info.size} bytes`;
    case "StorageBuffer":
      return `storage buffer, ${info.writable ? "read and write" : "read"}, ${
        info.stride} byte elements`;
    case "Counter": return "counter of the buffer";
    case "Texture":
      return `texture ${dimension}${info.multisampled ? " multisampled" : ""}, ${
        info.sample_type.replace("UnfilterableFloat", "unfilterable float").toLowerCase()}`;
    case "StorageTexture":
      return `storage texture ${dimension}, ${
        info.access.replace("ReadWrite", "read and write").toLowerCase()}`;
    case "Sampler": return info.comparison ? "comparison sampler" : "sampler";
  }
}

// A table without its empty columns.
function table(title, allHeads, allRows, note) {
  if (!allRows.length) return [];
  const used = allHeads.map((_, i) => allRows.some((cells) => (cells[i] ?? "") !== ""));
  const [heads, ...rows] = [allHeads, ...allRows].map((cells) => cells.filter((_, i) => used[i]));
  const box = element("div", { className: "table" }, element("h3", { textContent: title }),
    element("div", { className: "scroll" }, element("table", {},
      element("thead", {}, element("tr", {},
        ...heads.map((h) => element("th", { scope: "col", textContent: h })))),
      element("tbody", {}, ...rows.map((row) => element("tr", {}, ...row.map((cell, i) =>
        (cell instanceof Node ? element("td", {}, cell)
          : element("td", { className: i ? "" : "mono", textContent: cell ?? "" })))))))));
  if (note) box.append(element("p", { className: "note", textContent: note }));
  return [box];
}

function formatSelect(name, format) {
  const same = FORMATS.filter((f) => numberKind(f) === numberKind(format));
  const select = element("select", { ariaLabel: `Format of ${name}` },
    ...same.map((f) => element("option", { textContent: f, selected: f === format })));
  select.onchange = () => {
    formats = { ...formats, [name]: select.value };
    update();
    // The update makes a new menu.
    [...$("tables").querySelectorAll("select")]
      .find((s) => s.ariaLabel === select.ariaLabel)?.focus();
  };
  return select;
}

function showReflection(reflection) {
  const members = [];
  const add = (owner, prefix, list, base) => {
    for (const m of list) {
      const path = prefix + m.name;
      members.push([path, owner, base + m.offset, m.layout.size, typeName(m.layout),
        registerName(m.register)]);
      const [{ Struct: inner }, lengths] = elementOf(m.layout.ty);
      if (!inner) continue;
      add(owner, `${path}${"[0]".repeat(lengths.length)}.`, inner.members, base + m.offset);
    }
  };
  for (const binding of reflection.bindings) {
    const [, info] = kindOf(binding);
    add(binding.name, "", info.members ?? info.element?.ty.Struct?.members ?? [], 0);
  }
  const io = (list) => list.map((i) => [i.name, i.semantic,
    i.location !== null ? `@location(${i.location})` : `@builtin(${i.builtin})`,
    i.wgsl_type, i.interpolation]);
  const ioHeads = ["Name", "Semantic", "WGSL", "Type", "Interpolation"];
  const needs = [
    ...(reflection.workgroup_size
      ? [["workgroup size", reflection.workgroup_size.join(" x ")]] : []),
    ...reflection.features.map((f) => [f, "feature"]),
    ...reflection.limits.map((l) => [l.name, `limit, at least ${l.value}`]),
  ];
  $("tables").replaceChildren(
    ...table("Bindings", ["Name", "Group", "Binding", "Register", "Kind", "Format"],
      reflection.bindings.map((b) => [
        nameOf(b), b.group, b.binding, registerName(b.register), kindText(b),
        kindOf(b)[1].format && formatSelect(b.name, kindOf(b)[1].format),
      ])),
    ...table("Buffer members", ["Name", "Buffer", "Offset", "Size", "Type", "Register"], members),
    ...table("Inputs", ioHeads, io(reflection.inputs)),
    ...table("Outputs", ioHeads, io(reflection.outputs)),
    ...table("Workgroup, features and limits", ["Name", "Value"], needs),
  );
  if (!reflection.features.length && !reflection.limits.length) {
    $("tables").append(element("p", { className: "note",
      textContent: "The default features and limits of WebGPU are enough." }));
  }
  $("json").textContent = JSON.stringify(reflection, null, 2);
}

// ---- Preview ----

const canvas = $("canvas");
let program = null;
let playing = !matchMedia("(prefers-reduced-motion: reduce)").matches;
let dirty = true;
let clock;
let mouse = [0.4, 0.4];
const values = new Map();
const filled = new Set();

canvas.addEventListener("pointermove", (e) => {
  const box = canvas.getBoundingClientRect();
  mouse = [(e.clientX - box.left) / box.width, (e.clientY - box.top) / box.height];
  dirty = true;
});

function setPlaying(value) {
  playing = value;
  $("play").textContent = playing ? "Pause" : "Play";
}

// The shortest number that gives the same f32.
function shortFloat(x) {
  for (let digits = 1; digits < 9; digits++) {
    const short = Number(x.toPrecision(digits));
    if (Math.fround(short) === Math.fround(x)) return short;
  }
  return Number(x.toPrecision(9));
}

const showValue = (x, scalar) =>
  String(scalar === "Float" ? shortFloat(x) : scalar === "Bool" ? !!x : x);

function numberInput(field, i, label) {
  const float = field.scalar === "Float";
  const value = (values.get(field.key) ?? field.initial)[i];
  const input = element("input", {
    type: "number", step: float ? "any" : 1, ariaLabel: label,
    value: float ? shortFloat(value) : value,
  });
  input.oninput = () => {
    if (!Number.isFinite(input.valueAsNumber)) return;
    setValue(field, i, input.valueAsNumber);
  };
  return input;
}

function setValue(field, i, value) {
  const next = [...(values.get(field.key) ?? field.initial)];
  next[i] = value;
  values.set(field.key, next);
  dirty = true;
}

function fieldControl(field) {
  const { path, scalar, offsets } = field;
  if (field.live) return element("span", { className: "live", textContent: field.liveText });
  const now = values.get(field.key) ?? field.initial;
  if (scalar === "Bool" && offsets.length === 1) {
    return element("input", { type: "checkbox", checked: !!now[0], ariaLabel: path,
      onchange: (e) => setValue(field, 0, +e.target.checked) });
  }
  if (scalar === "Float" && offsets.length === 1) {
    const number = numberInput(field, 0, path);
    const range = element("input", { type: "range", step: "any", ariaLabel: `${path}, slider` });
    const show = (value) => {
      const ends = [0, 2 * field.initial[0], value];
      range.min = Math.min(...ends);
      range.max = Math.max(1, ...ends);
      range.value = value;
    };
    show(now[0]);
    range.addEventListener("input", () => {
      number.value = Number(range.valueAsNumber.toPrecision(3));
      setValue(field, 0, number.valueAsNumber);
    });
    number.addEventListener("input", () => show((values.get(field.key) ?? field.initial)[0]));
    return element("div", { className: "slider" }, range, number);
  }
  const component = (i) => (field.matrix
    ? `row ${Math.floor(i / field.columns)} column ${i % field.columns}` : "xyzw"[i]);
  const box = element("div", { className: "numbers" },
    ...offsets.map((_, i) => numberInput(field, i, `${path} ${component(i)}`)));
  box.style.setProperty("--columns", field.columns);
  return box;
}

const row = (name, control) => element("div", { className: "field" },
  element("span", { className: "mono", textContent: name }), control);

function showControls(limitNote) {
  const FIELDS = 32;
  const { fields, buffers, given, groups } = program;
  const parts = [];
  const group = (title, rows, note) => {
    if (!rows.length) return;
    const box = element("div", {}, element("h3", { textContent: title }), ...rows);
    if (note) box.append(element("p", { className: "note", textContent: note }));
    parts.push(box);
  };
  if (groups) {
    const inputs = groups.map((n, i) => element("input", { type: "number", min: 1, value: n,
      ariaLabel: `Thread groups ${"xyz"[i]}` }));
    const box = element("div", { className: "numbers" }, ...inputs);
    box.style.setProperty("--columns", 3);
    box.addEventListener("change", () => {
      program.setGroups(inputs.map((input) => input.valueAsNumber));
      program.groups.forEach((n, i) => (inputs[i].value = n));
      dirty = true;
    });
    group("Dispatch", [row("Thread groups", box)]);
  }
  group("Uniforms", fields.slice(0, FIELDS).map((f) => row(f.path, fieldControl(f))),
    fields.length > FIELDS ? `${fields.length - FIELDS} more values keep their defaults.` : "");
  const starts = [...new Set(buffers.map((b) => b.key))].map((key) => {
    const select = element("select", { ariaLabel: `Start of ${key}` },
      element("option", { value: "", textContent: "starts with zeros" }),
      element("option", { value: "1", textContent: "starts with numbers",
        selected: filled.has(key) }));
    select.onchange = () => {
      select.value ? filled.add(key) : filled.delete(key);
      dirty = true;
    };
    return row(key, select);
  });
  group("Resources", [
    ...given.map((g) => row(g.name, element("span", { className: "live", textContent: g.text }))),
    ...starts,
  ]);
  if (limitNote) parts.push(element("p", { className: "note", textContent: limitNote }));
  $("controls").replaceChildren(...parts);
}

function showResults(results) {
  const [LEAST, MOST] = [4, 16];
  $("results").replaceChildren(...results.flatMap((bytes, i) => {
    const buffer = program.buffers[i];
    const [before, after] = [filled.has(buffer.key) ? buffer.data : buffer.zeros, bytes]
      .map((b) => new DataView(b));
    const members = [...leaves(buffer.element, 0, "")];
    const columns = members.slice(0, 16);
    const inTable = new Set();
    let used = LEAST;
    const rows = Array.from({ length: Math.min(MOST, buffer.count) }, (_, n) =>
      columns.map((member) => {
        const leaf = { ...member, offsets: member.offsets.map((at) => at + n * buffer.stride) };
        leaf.offsets.forEach((at) => inTable.add(at));
        const was = read(before, leaf);
        const now = read(after, leaf);
        const same = now.every((x, k) => Object.is(x, was[k]));
        if (!same) used = Math.max(used, n + 1);
        return element("span", { className: same ? "mono same" : "mono",
          textContent: now.map((x) => showValue(x, leaf.scalar)).join(", ") });
      })).slice(0, used);
    const notes = [];
    if (buffer.count > 1 || columns.length < members.length) {
      const cut = columns.length < members.length
        ? `, ${columns.length} of ${members.length} members` : "";
      notes.push(`${count(rows.length, "element")} of ${buffer.count}${cut}.`,
        "Grey values did not change.");
    }
    const hidden = [];
    for (let at = 0; at < buffer.size; at += 4) {
      if (!inTable.has(at) && before.getUint32(at) !== after.getUint32(at)) hidden.push(at);
    }
    if (hidden.length) {
      const [n, at] = [Math.floor(hidden[0] / buffer.stride), hidden[0] % buffer.stride];
      const path = members.find((m) => m.offsets.includes(at))?.path;
      notes.push(`Not in the table: ${count(hidden.length, "changed value")}, the first ${
        path ? `is ${path} of` : "in"} element ${n}.`);
    }
    return table(buffer.name, ["Index", ...columns.map((m) => m.path || "Value")],
      rows.map((cells, n) => [n, ...cells]), notes.join(" "));
  }));
}

function noPreview(state, text, { again = false } = {}) {
  check("preview", state, text);
  $("no-preview").textContent = text;
  $("no-preview").hidden = false;
  $("again").hidden = !again;
  for (const id of ["canvas", "play", "image"]) $(id).hidden = true;
  $("results").replaceChildren();
  $("controls").replaceChildren();
}

function openPreview(note) {
  const { images, animated } = program;
  $("no-preview").hidden = $("again").hidden = true;
  canvas.hidden = !images.length;
  $("image").hidden = images.length < 2;
  $("image").replaceChildren(...images.map((image, i) =>
    element("option", { value: i, textContent: image.name })));
  $("results").replaceChildren();
  $("play").hidden = !animated;
  setPlaying(playing);
  showControls(note);
  dirty = true;
}

async function runProgram(isCurrent) {
  const context = canvas.getContext("webgpu");
  program.configure(context);
  let last = performance.now();
  while (isCurrent()) {
    await new Promise(requestAnimationFrame);
    const now = performance.now();
    if (playing && program.animated) clock.time += Math.min(0.1, (now - last) / 1000);
    last = now;
    if (!isCurrent() || !(dirty || (playing && program.animated))) continue;
    dirty = false;
    const { results, grows, tooSlow } = await program.frame({
      ...clock, mouse, values, filled, context, image: +$("image").value,
    });
    if (playing) clock.frame++;
    if (!isCurrent()) return;
    if (tooSlow) {
      const seconds = (tooSlow / 1000).toFixed(1);
      return noPreview("error", `One frame took ${seconds} s, so the preview stopped.`,
        { again: true });
    }
    if (results.length) showResults(results);
    if (grows) dirty = true;
    else check("preview", "ok", program.groups
      ? `ran ${count(program.groups.reduce((a, b) => a * b), "thread group")}`
      : canvas.hidden ? "draws without a color" : `draws ${canvas.width} x ${canvas.height}`);
  }
}

let generation = 0;
let turn = Promise.resolve();

// Compiles the translation with this browser and runs it. One at a time: a new one
// waits until the last frame of the old one is done.
function startBrowser(result, options) {
  const mine = ++generation;
  const isCurrent = () => mine === generation;
  if (!navigator.gpu) {
    check("browser", "none", "not checked: no WebGPU here");
    return noPreview("none", "not run: this browser has no WebGPU");
  }
  check("browser", "busy", "compiles it");
  check("preview", "busy", "waits");
  turn = turn.then(async () => {
    program?.destroy();
    program = null;
    if (!isCurrent()) return;
    const { wgsl } = options.target === "webgpu" ? result
      : translate({ ...options, target: "webgpu" });
    // A loop always has a limit in the preview, because a long frame can stop the whole screen.
    const limit = Math.min(options.loop_limit ?? LOOP_LIMIT, LOOP_LIMIT);
    const limited = limit !== options.loop_limit && /\b(loop|for|while)\b/.test(wgsl);
    const runWgsl = limited
      ? translate({ ...options, target: "webgpu", loop_limit: limit }).wgsl : wgsl;
    const onLost = (message) => {
      generation++;
      if ($("check-browser").dataset.state === "busy") check("browser", "none", "not checked");
      noPreview("error", message, { again: true });
    };
    const { messages, error, refused, milliseconds, program: compiled } = await compile({
      wgsl, runWgsl, reflection: result.reflection, stage: options.stage, onLost,
    });
    if (!isCurrent()) return compiled?.destroy();
    const errors = messages.filter((m) => m.severity === "error");
    // naga and wgpu can need another text than a browser.
    const shown = wgsl === output;
    showMessages($("wgsl-messages"), [
      ...outputMessages,
      ...(shown ? messages : messages.map(({ severity, message }) => ({ severity, message }))),
      ...(error ? [{ rendered: error }] : []),
    ], selectOutput);
    if (shown) showCode($("output"), output, messages.filter((m) => m.severity !== "info"));
    const text = shown ? "the WGSL" : "the WGSL for browsers";
    if (errors.length) {
      check("browser", "error", `rejects ${text}: ${count(errors.length, "error")}`);
      return noPreview("none", "not run");
    }
    if (error) {
      check("browser", "error", "rejects the pipeline");
      return noPreview("none", "not run");
    }
    check("browser", "ok", `compiled ${shown ? "it" : text} in ${milliseconds.toFixed(0)} ms`);
    if (refused) {
      return noPreview("error",
        `not run: this browser rejects the text with the loop limit of the preview: ${refused}`);
    }
    if (!compiled) return noPreview("none", "not run: a vertex shader is only compiled");
    program = compiled;
    openPreview(limited && `Here a shader stops its loops after ${limit} passes in total.`);
    await runProgram(isCurrent);
  }).catch((e) => {
    if (!isCurrent()) return;
    if (e.unable) check("browser", "none", `not checked: ${e.message}`);
    else check("browser", "error", e.message);
    noPreview("none", "not run");
  });
}

// ---- Update ----

// The WGSL on the page, and what naga says about it.
let output = "";
let outputMessages = [];

function showDiagnostics({ diagnostics, errors, warnings }) {
  const text = $("source").value;
  showMarks(text, diagnostics);
  showCode($("editor"), text,
    diagnostics.filter(isPlaced).map((d) => ({ ...d, line: physicalLine(text, d.start) })));
  const more = errors + warnings - diagnostics.length;
  const rest = more ? [{ severity: "", message: count(more, "more message") }] : [];
  showMessages($("messages"), [...diagnostics, ...rest], selectSource);
}

function update() {
  const options = settings();
  saveLink();
  let result;
  try {
    result = translate(options);
    if (result.wgsl === null && Object.keys(formats).length) {
      // A chosen format goes when it does not fit the type of its texture any more.
      const { reflection } = translate({ ...options, texture_formats: {} });
      for (const binding of reflection?.bindings ?? []) {
        const { format } = kindOf(binding)[1];
        if (format && numberKind(format) !== numberKind(formats[binding.name])) {
          delete formats[binding.name];
        }
      }
      if (reflection) result = translate(options);
    }
  } catch (e) {
    const trap = e instanceof WebAssembly.RuntimeError || e instanceof RangeError;
    check("translation", "error", trap ? "wgslift stopped. This is a bug: please report the shader."
      : `wrong settings: ${e}`);
    if (trap) loadTranslator();
    return fail();
  }
  showDiagnostics(result);
  const warnings = result.warnings ? `, ${count(result.warnings, "warning")}` : "";
  if (result.wgsl === null) {
    check("translation", "error", count(result.errors, "error") + warnings);
    return fail();
  }
  document.body.classList.remove("stale");
  check("translation", "ok", `${result.milliseconds < 0.1 ? "less than 0.1"
    : result.milliseconds.toFixed(1)} ms${warnings}`);
  // The translator gives naga another text for the wave functions.
  const other = options.target === "webgpu" && result.reflection.features.includes("subgroups");
  check("naga", result.naga ? "error" : "ok",
    `${result.naga ? "rejects" : "accepts"} the WGSL${other ? " for naga" : ""}`);
  outputMessages = result.naga ? [{ rendered: result.naga }] : [];
  showCode($("output"), result.wgsl);
  output = result.wgsl;
  showMessages($("wgsl-messages"), outputMessages);
  showReflection(result.reflection);
  startBrowser(result, options);
}

// The last good output stays on the page, but grey and with a label.
function fail() {
  generation++;
  document.body.classList.toggle("stale", output !== "");
  check("naga", "none", "not run");
  check("browser", "none", "not run");
  check("preview", "none", "not run");
}

function clearOutput() {
  output = "";
  showCode($("output"), "");
  $("wgsl-messages").replaceChildren();
  $("tables").replaceChildren();
  $("json").textContent = "";
  noPreview("none", "not run");
}

// ---- Links ----

const pipe = async (bytes, stream) =>
  new Uint8Array(await new Response(new Blob([bytes]).stream().pipeThrough(stream)).arrayBuffer());

async function pack(value) {
  const json = new TextEncoder().encode(JSON.stringify(value));
  const bytes = await pipe(json, new CompressionStream("deflate-raw"));
  const text = Array.from(bytes, (b) => String.fromCharCode(b)).join("");
  return btoa(text).replaceAll("+", "-").replaceAll("/", "_").replaceAll("=", "");
}

async function unpack(text) {
  const packed = atob(text.replaceAll("-", "+").replaceAll("_", "/"));
  const bytes = Uint8Array.from(packed, (c) => c.charCodeAt(0));
  const json = await pipe(bytes, new DecompressionStream("deflate-raw"));
  return JSON.parse(new TextDecoder().decode(json));
}

let examples = [];
const shaderOf = (example) => ({
  stage: example.stage, dialect: example.dialect, entry: "main", target: "webgpu",
  bounds_checks: true, loop_limit: null, texture_formats: {}, source: example.source,
});
const currentShader = () => ({ ...settings(), source: $("source").value });

function currentExample() {
  const shader = JSON.stringify(currentShader());
  return examples.find((e) => JSON.stringify(shaderOf(e)) === shader);
}

async function link() {
  const example = currentExample();
  $("example").value = example?.name ?? "";
  return example ? `#example=${example.name}` : `#shader=${await pack(currentShader())}`;
}

let linkTimer;
// Safari allows 100 changes of the address in 30 seconds.
function saveLink() {
  clearTimeout(linkTimer);
  linkTimer = setTimeout(async () => history.replaceState(null, "", await link()), 400);
}

function openShader(shader) {
  $("source").value = shader.source;
  for (const id of ["stage", "dialect", "target"]) {
    $(id).value = shader[id];
    if (!$(id).value) $(id).selectedIndex = 0;
  }
  $("entry").value = shader.entry ?? "main";
  $("loop-limit").value = shader.loop_limit ?? "";
  $("bounds-checks").checked = shader.bounds_checks !== false;
  formats = Object.fromEntries(Object.entries(shader.texture_formats ?? {})
    .filter(([, format]) => FORMATS.includes(format)));
  clock = { time: playing ? 0 : 1, frame: 0 };
  values.clear();
  filled.clear();
  clearOutput();
  $("editor").scrollTo(0, 0);
  $("output").scrollTo(0, 0);
  update();
}

async function openLink() {
  const [, kind, text] = /^#(example|shader)=(.+)$/.exec(location.hash) ?? [];
  const example = examples.find((e) => kind === "example" && e.name === text) ?? examples[0];
  $("example").value = example.name;
  if (kind !== "shader") return openShader(shaderOf(example));
  const shader = await unpack(text).catch(() => null);
  if (typeof shader?.source === "string") return openShader(shader);
  openShader(shaderOf(example));
  check("translation", "error", "The link is not complete, so this is an example.");
}

// The last shader of the user that an example replaced.
let own = null;

function openExample(name) {
  const example = examples.find((e) => e.name === name);
  const next = example ? shaderOf(example) : own;
  if (!currentExample()) {
    own = currentShader();
    $("example").options[0].disabled = false;
    // The Back button of the browser gives it, too.
    history.pushState(null, "");
  }
  openShader(next);
}

// ---- Start ----

let updateTimer;
const updateSoon = () => {
  clearTimeout(updateTimer);
  updateTimer = setTimeout(update, 150);
};
$("source").addEventListener("input", () => {
  showCode($("editor"), $("source").value);
  updateSoon();
});
$("settings").addEventListener("submit", (e) => e.preventDefault());
$("settings").addEventListener("input", (e) => {
  if (e.target.id === "example") openExample(e.target.value);
  else updateSoon();
});
// The field shows the limit that is used.
$("loop-limit").addEventListener("change", () => {
  $("loop-limit").value = settings().loop_limit ?? "";
});
$("play").addEventListener("click", () => setPlaying(!playing));
$("again").addEventListener("click", update);
$("image").addEventListener("change", () => (dirty = true));
addEventListener("hashchange", openLink);

function copyButton(button, text) {
  const label = button.textContent;
  button.addEventListener("click", async () => {
    try {
      await navigator.clipboard.writeText(await text());
      button.textContent = "Copied";
    } catch {
      button.textContent = "Not copied";
    }
    setTimeout(() => (button.textContent = label), 1200);
  });
}
copyButton($("copy"), () => output);
copyButton($("share"), async () => new URL(await link(), location.href).href);

await loadTranslator();
examples = JSON.parse(translator.examples());
// The browser compiles each function at its first call. That is not a part of the time
// that the page shows, so the translator runs once before.
for (const { source, ...options } of examples.map(shaderOf)) {
  translator.translate(JSON.stringify(options), source);
}
$("example").append(...examples.map((e) =>
  element("option", { value: e.name, textContent: e.title })));
await openLink();
