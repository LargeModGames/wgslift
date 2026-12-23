import { $, REPOSITORY, calm, count, element, icon, marked, narrow, wide } from "./dom.js";
import { createEditor } from "./editor.js";
import { fillGallery, markExample } from "./gallery.js";
import { Player, createProgram, openDevice } from "./gpu/index.js";
import { hlsl, wgsl } from "./languages.js";
import { showAbout } from "./panels/about.js";
import { refreshViews, showBindings } from "./panels/bindings.js";
import { showControls } from "./panels/controls.js";
import { showOptions } from "./panels/options.js";
import { showValues } from "./panels/values.js";
import { createSeam } from "./seam.js";
import {
  BLANK, changedFiles, exampleOf, fetchExample, fetchIndex, isChanged, keep, linkOf, makeRoom, openExample, openFree, openOwn,
  swapOwn,
} from "./session.js";
import { DIALECTS, readLink } from "./share.js";
import { splitter } from "./splitter.js";
import { isTrusted, load, look, saveLook, trust } from "./storage.js";
import { entryPoints, loadCompiler, translate } from "./translator.js";

const root = document.documentElement;
const main = $("main");

let index = [];
let session = null;
let entries = [];
// The last translation: the passes and which one the page shows.
let passes = [];
let pass = 0;
// The passes of the last good one. They stay on the page after an error.
let good = [];
let messages = [];
let message = 0;
let warningsOpen = false;

const errorsOf = () => messages.filter((m) => m.severity === "error");
const compare = () => root.classList.contains("compare");

// ---- Editors ----

const source = createEditor($("source"), {
  language: hlsl, label: "HLSL",
  keys: "Press Escape, then Tab, to leave the editor. F8 goes to the next error.",
  on: {
    change: () => edited(), caret: () => seam?.caret(), submit: () => compileNow(),
    hover: (at) => seam?.hover(source, at), press: () => seam?.press(source), scroll: () => seam?.scrolled(source),
  },
});
const output = createEditor($("output"), {
  language: wgsl, label: "WGSL", readOnly: true, keys: "This text is read only.",
  on: {
    caret: () => seam?.caret(), submit: () => compileNow(), hover: (at) => seam?.hover(output, at),
    press: () => seam?.press(output), scroll: () => seam?.scrolled(output),
  },
});
const seam = createSeam($("seam"), source, output);

function showFiles() {
  const changed = new Set(changedFiles(session));
  const wrong = new Set(errorsOf().filter((m) => !m.unsupported).map((m) => m.file));
  $("files").replaceChildren(...session.example.files.map((file) => {
    const button = element("button", { type: "button", textContent: file, onclick: () => showFile(file) });
    button.setAttribute("aria-pressed", file === source.name);
    button.classList.toggle("changed", changed.has(file));
    button.classList.toggle("wrong", wrong.has(file));
    if (changed.has(file)) button.title = "Changed";
    return button;
  }));
  const own = isChanged(session);
  $("reset").disabled = !own && !before;
  $("reset").textContent = before ? "Undo reset" : "Reset";
}

// The pass that shows the WGSL of a file, or -1.
function passOf(file) {
  const main = passes.findLastIndex((p) => p.file === file && p.entry === "main");
  return main < 0 ? passes.findLastIndex((p) => p.file === file) : main;
}

function showFile(file) {
  if (file === source.name) return;
  source.show(file);
  if (passOf(file) >= 0) pass = passOf(file);
  showFiles();
  showOutput(false);
  mark();
}

// ---- Opening ----

let before = null;

function open(next) {
  if (keepTimer) keepNow();
  session = next;
  before = null;
  entries = [];
  passes = good = messages = [];
  pass = -1;
  warningsOpen = false;
  stopped = blocked = null;
  const { example } = session;
  source.load(session.files, example.files[0]);
  output.output("", false);
  $("no-wgsl").hidden = true;
  $("pick").firstElementChild.textContent = example.title;
  $("mine").hidden = isMine();
  document.title = `${example.title}, wgslift playground`;
  $("canvas").setAttribute("aria-label", `The picture of ${example.title}`);
  markExample(example.id);
  showAbout(example);
  showBindings(null, {});
  main.classList.toggle("plain", !Object.keys(example.parameters ?? {}).length);
  showControls([], "", null);
  showValues([]);
  $("canvas").classList.add("waiting");
  $("time").textContent = clock(0);
  for (const id of ["rate", "cost", "pixels"]) $(id).textContent = "";
  player?.pause();
  showPoster();
  showFiles();
  showMessages();
  showPicture();
  return compile();
}

async function openAddress() {
  let link = null;
  let problem = "";
  try {
    link = await readLink(location.hash);
  } catch (error) {
    problem = error.message;
  }
  if (location.hash === "#own") return open(openOwn());
  const id = index.some((e) => e.id === link?.id) ? link.id : null;
  if (link && link.id !== null && !id) problem = `There is no example "${link.id}", so this is another one.`;
  const isFree = link?.id === null && Object.keys(link.files).length > 0;
  let next;
  if (isFree) {
    next = openFree(link.files, link.options, "link");
    next.values = link.values;
  } else {
    const example = await fetchExample(id ?? index[0].id);
    next = openExample(example, id && link.files ? link : null);
  }
  if (!next.trusted) next.trusted = !isFree && !isChanged(next) ? true : await isTrusted(next.files);
  await open(next);
  if (problem) say("bad", problem);
}

const isMine = () => session?.free && session.home === "local";

// Opens an own shader. The text of the page is selected, so a paste takes its place.
function openMine(next) {
  if (location.hash !== "#own") history.pushState(null, "", "#own");
  open(next);
  if (narrow.matches) showTab("hlsl");
  else source.go(0, Object.values(BLANK).includes(source.text) ? source.text.length : 0);
}

function startFree(files, options) {
  if (keepTimer) keepNow();
  makeRoom();
  openMine(openFree(files, options));
}

const ownShaders = () => ({
  ...(load("own") && !isMine() && { "Continue your last one": () => openMine(openOwn()) }),
  ...(load("own-before") && { "Continue the one before": () => {
    if (keepTimer) keepNow();
    swapOwn();
    openMine(openOwn());
  } }),
  "New pixel shader": () => startFree({ "shader.hlsl": BLANK.pixel }, { stage: "pixel" }),
  "New compute shader": () => startFree({ "shader.hlsl": BLANK.compute }, { stage: "compute" }),
});

// ---- Translation ----

let timer;
let turn = 0;

function edited() {
  if (!session) return;
  before = null;
  clearTimeout(timer);
  timer = setTimeout(compile, 120);
}

function compileNow() {
  if (stopped) again();
  else compile();
}

const settings = () => {
  const { dialect, target, bounds_checks, loop_limit } = session.options;
  return { translate, dialect, target, settings: { bounds_checks, loop_limit } };
};

const keyOf = ({ file, entry }) => `${file} ${entry}`;

// The vertex shader gives all that the pixel shader reads.
function fits(outputs, inputs) {
  const place = ({ location, wgslType, interpolation }) => `${location} ${wgslType} ${interpolation}`;
  const given = outputs.map(place);
  return inputs.every((i) => i.location === null || given.includes(place(i)));
}

// Of a free shader runs the entry point that the user chose, else the only vertex and the only
// pixel shader when they fit, else the first pixel, compute or vertex shader. `next` is a new choice.
async function translateFree(opened, next) {
  const { options, files, example, run: last } = opened;
  const [file] = example.files;
  const found = await entryPoints({ file, files, stage: "pixel", dialect: options.dialect, entry: "main", target: "webgpu", bounds_checks: true }, files[file]);
  if (opened === session) entries = found;
  const make = (run) => {
    opened.run = run;
    return createProgram(null, exampleOf(opened), settings());
  };
  // A choice waits when an edit takes its entry point away.
  const here = found.some((e) => e.name === options.entry);
  opened.known ||= here;
  if (!next && options.entry && (here || !opened.known)) return make({ [options.stage]: options.entry });
  if (!found.length) return make(last ?? { [options.stage]: "main" });

  const [[pixel, ...pixels], [compute], [vertex, ...vertices]] = ["pixel", "compute", "vertex"]
    .map((stage) => found.filter((e) => e.stage === stage).map((e) => e.name));
  let result;
  if (pixel && vertex && !pixels.length && !vertices.length) {
    result = await make({ vertex, pixel });
    const [from, to] = result.passes.map((p) => p.result.reflection);
    // An error in one of the two does not part them.
    if (from && to ? !fits(from.outputs, to.inputs) : !last?.vertex || !last.pixel) result = null;
  }
  result ??= await make(pixel ? { pixel } : compute ? { compute } : { vertex });
  if (next && !result.passes.some((p) => p.entry === next.entry)) {
    Object.assign(options, { entry: next.entry, stage: next.stage });
    return make({ [next.stage]: next.entry });
  }
  if (next || result.passes.every((p) => p.result.reflection)) options.entry = undefined;
  return result;
}

function takeTexts() {
  session.files = Object.fromEntries(session.example.files.map((f) => [f, source.textOf(f)]));
}

async function compile() {
  clearTimeout(timer);
  const next = wanted;
  wanted = null;
  const mine = ++turn;
  const opened = session;
  takeTexts();
  const slow = setTimeout(() => say("", "Compiling"), 200);
  let result;
  try {
    result = await (opened.free ? translateFree(opened, next) : createProgram(null, exampleOf(opened), settings()));
  } catch (error) {
    result = { passes: [], problems: [{ kind: "failure", message: error.message, bug: error.kind === "trap" }] };
  }
  clearTimeout(slow);
  if (mine !== turn) return;
  if (!opened.trusted && !opened.free && !isChanged(opened)) opened.trusted = true;
  passes = result.passes;
  collect(result.problems);
  if (opened.free) pass = passes.findIndex((p) => keyOf(p) === (next ? keyOf(next) : shownPass));
  if (!passes[pass]) pass = Math.max(0, opened.free ? passes.length - 1 : passOf(source.name));
  const works = !errorsOf().length;
  if (works) good = passes;
  else blocked = null;
  showStatus();
  showOutput(true);
  showMessages();
  showFiles();
  showPicture();
  showOptionsNow();
  keepSoon();
  // After a lost device nothing starts by itself.
  if (works && opened.trusted && stopped?.reason !== "lost") run();
}

// All messages: errors first, each one once.
function collect(problems) {
  const seen = new Set();
  const list = passes.flatMap(({ result }, i) => [
    ...(result?.diagnostics ?? []).map((d) => ({
      severity: d.severity, text: d.message, file: d.file, line: d.line, column: d.column,
      from: d.start, to: d.start + d.length, unsupported: d.unsupported,
    })),
    ...(result?.naga ? [{ severity: "error", text: `naga rejects the WGSL: ${result.naga}`, pass: i, bug: true }] : []),
  // The page is the host, and it sets the uniforms.
  ]).filter((m) => m.text !== "the value of a uniform is ignored; the host sets it");
  for (const p of problems) {
    if (p.kind === "browser") {
      // The first line says what is wrong. A report gets the rest too.
      const [, first = p.message] = /error: (.+)/.exec(p.message) ?? [];
      list.push({ severity: "error", text: `This browser rejects the WGSL. This is a bug in wgslift: ${first}`, detail: p.message,
        pass: passes.findIndex((t) => t.pass === p.pass && (!p.stage || t.stage === p.stage)),
        wgslLine: p.line, bug: true });
    } else if (p.kind === "example" || p.kind === "failure" || (p.kind === "translate" && !list.length)) {
      list.push({ severity: "error", text: p.message, bug: p.bug });
    }
  }
  messages = list.filter((m) => {
    const key = `${m.text} ${m.file} ${m.from}`;
    return !seen.has(key) && seen.add(key);
  }).sort((a, b) => (b.severity === "error") - (a.severity === "error"));
  message = 0;
}

function say(kind, text) {
  const box = $("translated");
  box.className = kind;
  if (box.textContent !== text) box.textContent = text;
}

const duration = (ms) => (ms < 0.1 ? "less than 0.1 ms" : `${ms.toFixed(ms < 100 ? 1 : 0)} ms`);

function showStatus() {
  const errors = errorsOf().length;
  const warnings = messages.length - errors;
  const time = passes.reduce((sum, p) => sum + (p.result?.milliseconds ?? 0), 0);
  const missing = messages.filter((m) => m.unsupported).length;
  if (errors) {
    say(errors > missing ? "bad" : "doubt", [errors > missing && count(errors - missing, "error"), missing && `${missing} not supported`].filter(Boolean).join(", "));
  } else {
    say("good", `Translated ${passes.length > 1 ? `${passes.length} entry points ` : ""}in ${duration(time)}`);
  }
  $("warnings").hidden = !warnings;
  $("warnings").textContent = count(warnings, "warning");
  $("naga").textContent = errors ? "" : `naga accepts ${passes.length > 1 ? "all" : "it"}`;
  $("browser").textContent = "";
}

// ---- WGSL ----

let shownPass = null;
// What the menu of the entry points lists, and the one that the user chose there.
let menu = [];
let wanted = null;

function showOutput(flash) {
  // After an error the last good text stays, in grey.
  const list = passes[pass]?.result?.wgsl ? passes : good;
  const stale = list === good && good !== passes;
  // The entry points of a free shader can be others after an edit.
  const now = (stale && session.free && good.find((p) => keyOf(p) === shownPass)) || (list[pass] ?? list[0]);
  const key = now ? keyOf(now) : null;
  output.output(now?.result.wgsl ?? "", flash && key === shownPass);
  if (key !== shownPass) output.scrollTo(0);
  shownPass = key;
  output.stale(stale);
  const text = now?.result.wgsl;
  const lines = text ? text.trimEnd().split("\n").length : 0;
  menu = session.free && entries.length > 1
    ? entries.map((e) => ({ file: session.example.files[0], entry: e.name, stage: e.stage })) : list;
  $("length").classList.toggle("old", stale);
  $("length").textContent = !now ? "" : stale ? "last good WGSL" : `${now.stage}${menu.length > 1 ? "" : ` ${now.entry}`}, ${count(lines, "line")}, ${
    (text.length / 1024).toFixed(1)} KB`;
  $("pass").hidden = menu.length < 2;
  $("pass").replaceChildren(...menu.map((p, i) => element("option", {
    value: i, textContent: session.free ? p.entry : `${p.file.replace(/\.\w+$/, "")}: ${p.entry}`,
    selected: session.free ? keyOf(p) === key : p === now,
  })));
  $("copy").disabled = $("download").disabled = !text || stale;
  $("no-wgsl").hidden = !!text;
  seam.update();
  listBindings(now);
  $("open-options").firstElementChild.textContent = `${DIALECTS[session.options.dialect]}${now ? `, ${now.stage}` : ""}`;
}

function listBindings(now) {
  const { free, options } = session;
  showBindings(now, {
    light: seam.name, json: copy, refresh: showViews, format: free ? (name, format) => {
      options.formats = { ...options.formats, [name]: format };
      compile();
    } : null,
  });
}

const blink = (button, text, kind = "done") => {
  button.dataset.label ??= button.textContent;
  button.textContent = text;
  button.classList.add(kind);
  clearTimeout(button.timer);
  button.timer = setTimeout(() => {
    button.textContent = button.dataset.label;
    button.classList.remove(kind);
  }, 1800);
};

async function copy(button, text, done = "Copied") {
  try {
    await navigator.clipboard.writeText(text);
    blink(button, done);
    return true;
  } catch {
    blink(button, "Not copied", "held");
    return false;
  }
}

const wgslName = () => {
  const { file, entry } = good[pass] ?? good[0];
  return `${file.replace(/\.\w+$/, "")}${entry === "main" ? "" : `.${entry}`}.wgsl`;
};

// ---- Messages ----

const places = (m) => m.from !== null && m.from !== undefined && source.textOf(m.file) !== undefined;

function mark() {
  source.diagnose(messages.filter((m) => m.file === source.name && places(m))
    .map((m) => ({ from: m.from, to: m.to, severity: m.unsupported ? "warning" : m.severity, message: m.text })));
  output.paint("wrong", messages.filter((m) => m.wgslLine && m.pass === pass).map((m) => {
    const from = lineStart(m.wgslLine);
    return { from, to: from };
  }));
}

// The place of a line in the WGSL.
function lineStart(line) {
  const { doc } = output.view.state;
  return doc.line(Math.min(line, doc.lines)).from;
}

function showMessages() {
  mark();
  const m = messages[message];
  const strip = $("strip");
  strip.hidden = !m || (m.severity !== "error" && !warningsOpen);
  if (strip.hidden) return;
  strip.classList.toggle("warn", m.unsupported || m.severity !== "error");
  const file = m.file && m.file !== source.name ? `${m.file}:` : "";
  const [place, text] = $("problem").children;
  place.textContent = m.line ? `${file}${m.line}:${m.column}${m.unsupported ? ", not supported" : ""}` : m.wgslLine ? `WGSL ${m.wgslLine}`
    : m.severity === "error" ? "Error" : "Warning";
  text.replaceChildren(...marked(m.text));
  $("problem").disabled = !places(m) && !m.wgslLine;
  const [number] = document.querySelector(".steps").children;
  number.textContent = `${message + 1} of ${messages.length}`;
  document.querySelector(".steps").hidden = messages.length < 2;
  $("report").hidden = !m.bug;
  if (m.bug) $("report").href = report(m);
  offerRescue();
}

// The text of an example can become another shader, which the passes do not fit.
async function offerRescue() {
  const button = $("rescue");
  button.hidden = true;
  if (session.free || !errorsOf().length) return;
  const file = source.name;
  const own = passes.filter((p) => p.file === file);
  if (!own.length) return;
  const mine = turn;
  const { dialect } = session.options;
  const found = await entryPoints({ file, files: session.files, stage: "pixel", dialect, entry: "main", target: "webgpu", bounds_checks: true },
    session.files[file]).catch(() => []);
  if (mine !== turn || !found.length || own.every((p) => found.some((e) => e.name === p.entry && e.stage === p.stage))) return;
  button.hidden = false;
  button.textContent = "Open as your own shader";
  button.onclick = () => startFree({ "shader.hlsl": session.files[file] }, { dialect });
}

function goTo(step) {
  if (!messages.length) return;
  message = (message + step + messages.length) % messages.length;
  if (messages[message].severity !== "error") warningsOpen = true;
  visit();
}

function visit() {
  const m = messages[message];
  if (places(m)) {
    if (narrow.matches) showTab("hlsl");
    showFile(m.file);
    source.go(m.from, m.to);
  } else if (m.wgslLine) {
    if (!compare()) showTab("wgsl");
    pass = m.pass;
    showOutput(false);
    output.go(lineStart(m.wgslLine));
  }
  showMessages();
}

// Opens GitHub with a text that the user can read and change. It sends nothing by itself.
function report(m) {
  const { file, entry, stage } = passes[m.pass ?? pass] ?? { file: source.name };
  const text = session.files[file];
  const body = `${m.detail ?? m.text}\n\nDialect: ${session.options.dialect}, stage: ${stage}, entry point: ${entry}\nBrowser: ${
    navigator.userAgent}\n\n\`\`\`hlsl\n${text.slice(0, 4000)}${text.length > 4000 ? "\n// cut here" : ""}\n\`\`\`\n`;
  return `${REPOSITORY}/issues/new?${new URLSearchParams({ title: m.text.split("\n")[0].slice(0, 120), body })}`;
}

// ---- The picture ----

let gpu = null;
let gpuProblem = null;
let player = null;
let program = null;
let programSession = null;
// Why the picture stands still: a stop of the player, or a need that the device does not meet.
let stopped = null;
let blocked = null;
let waitsForFrame = false;
let acted = false;

const REASONS = {
  "no-webgpu": "This browser has no WebGPU, so the shader does not run here.",
  "no-adapter": "This browser has WebGPU, but it found no graphics card for it.",
  "no-device": "The graphics card is there, but the browser cannot use it. A restart of the browser can help.",
};

function showPoster() {
  const poster = $("poster");
  clearTimeout(posterTimer);
  const { example, trusted } = session;
  const has = !!example.poster && trusted;
  poster.hidden = !has;
  const url = `examples/${example.id}/${example.poster}`;
  if (has && poster.getAttribute("src") !== url) poster.src = url;
}

function notice(text, ...buttons) {
  $("notice").hidden = false;
  $("transport").hidden = true;
  $("notice").replaceChildren(element("p", { textContent: text }), ...buttons.map(([textContent, onclick]) =>
    element("button", { type: "button", textContent, onclick })));
}

function showPicture() {
  const { trusted, example } = session;
  $("ask").hidden = trusted;
  const changed = changedFiles(session);
  $("ask").lastElementChild.textContent = session.free ? "" : `${changed.join(", ") || "Options"}, changed from ${example.title}`;
  const recorded = $("poster").hidden ? "" : "Recorded picture. ";
  if (trusted && gpuProblem) notice(recorded + REASONS[gpuProblem]);
  else if (trusted && stopped) {
    const slow = stopped.reason === "slow";
    const { refused } = stopped;
    const text = slow ? `One frame took ${(stopped.milliseconds / 1000).toFixed(1)} s, so ${
      refused && programSession === session ? "the change does not run" : "it stopped"}.`
      : stopped.reason === "lost" ? `The graphics device was lost.${recorded && " This is a recorded picture."}` : `The browser stopped the shader. ${(stopped.message ?? "").split("\n")[0]}`;
    notice(text, ...(slow && !refused ? [["Run at half size", () => {
      setScale("0.5");
      again();
    }]] : []), ["Run again", again]);
  } else if (trusted && blocked) {
    notice(recorded + blocked);
  } else if (trusted && errorsOf().length && (programSession !== session || program.blank)) {
    notice(messages[0].bug ? `${recorded}The shader does not run.` : "The shader does not run yet. The messages say why.");
  } else {
    $("notice").hidden = true;
    $("transport").hidden = false;
  }
  if (!$("notice").hidden && programSession !== session) {
    main.classList.add("plain");
    showControls([], "The controls work when the shader runs.", null);
    showTab();
  }
  for (const button of $("transport").querySelectorAll("button")) button.disabled = !program || !trusted;
  $("held").hidden = !(errorsOf().length && program && programSession === session);
}

async function useDevice() {
  if (gpu || gpuProblem) return !!gpu;
  try {
    gpu = await openDevice();
  } catch (error) {
    gpuProblem = REASONS[error.reason] ? error.reason : "no-device";
    return false;
  }
  player = new Player($("canvas"), gpu, { onFrame, onStop });
  player.scale = $("scale").value === "auto" ? "auto" : Number($("scale").value);
  return true;
}

let building = false;
let buildAgain = false;

// One build at a time, and each program that is built is shown: it can own resources of the old one.
async function run() {
  buildAgain = true;
  if (building) return;
  building = true;
  while (buildAgain) {
    buildAgain = false;
    await build().catch((error) => {
      blocked = `The shader does not run: ${error.message}`;
    });
    showPicture();
  }
  building = false;
}

async function build() {
  const opened = session;
  if (!await useDevice()) return;
  const start = performance.now();
  const next = await createProgram(gpu, exampleOf(opened), {
    ...settings(), format: navigator.gpu.getPreferredCanvasFormat(), previous: program,
  });
  const time = performance.now() - start;
  const current = opened === session;
  if (current) {
    const need = next.problems.find((p) => p.kind === "feature" || p.kind === "limit");
    blocked = need ? `Needs ${need.feature ?? need.message}. This device does not have it.` : null;
    if (next.problems.some((p) => p.kind === "browser" || p.kind === "example")) {
      collect(next.problems);
      showStatus();
      showMessages();
      const [{ wgslLine, pass: at }] = messages;
      if (wgslLine && at === pass) output.go(lineStart(wgslLine), undefined, false);
    }
  }
  if (!next.program) return;
  setValues(next.program, opened.values);
  // The first frames have a small size, and one that is too slow stops it: see onStop.
  if (!await player.show(next.program)) {
    if (stopped) stopped.refused = true;
    return;
  }
  const isNew = programSession !== opened;
  program = next.program;
  programSession = opened;
  if (opened !== session) return;
  stopped = null;
  waitsForFrame = true;
  if (isNew && calm.matches && !acted) await player.seek(opened.example.still ?? 0);
  else if (isNew) player.play();
  if (program.blank) blocked = "A vertex shader alone draws nothing. It is translated and checked.";
  const pipelines = new Set(next.passes.map((p) => p.pass)).size;
  $("browser").textContent = `WebGPU built ${pipelines > 1 ? `${pipelines} pipelines` : "it"} in ${time.toFixed(0)} ms`;
  good = passes = next.passes.length ? next.passes : passes;
  listBindings(passes[pass]);
  fillControls();
  showPlaying();
}

// Gives the program the values of the session, and the first one for each other parameter.
function setValues(target, values) {
  for (const { path, initial, value } of target.parameters) {
    const list = values[path] ?? [initial].flat();
    if (String(list) !== String(value)) target.set(path, list.length === 1 ? list[0] : list);
  }
}

function fillControls() {
  const { parameters, usesCamera, usesPointer } = program;
  $("canvas").classList.toggle("drag", usesCamera);
  const hint = program.blank ? "" : usesCamera ? "Drag the picture to turn the camera."
    : usesPointer ? "The shader reads the pointer: move it over the picture." : "";
  main.classList.toggle("plain", !parameters.length);
  showControls(parameters.map((p) => ({ ...p, value: session.values[p.path] ?? p.initial })),
    parameters.length ? hint : "This shader has no values to change.", (path, list) => {
      if (list) session.values[path] = list;
      else delete session.values[path];
      setValues(program, session.values);
      acted = true;
      before = null;
      showFiles();
      keepSoon();
    });
  showTab();
}

let posterTimer;
function hidePoster(delay) {
  clearTimeout(posterTimer);
  posterTimer = setTimeout(() => ($("poster").hidden = true), delay);
}

const clock = (time) => `${String(Math.floor(time / 60)).padStart(2, "0")}:${(time % 60).toFixed(1).padStart(4, "0")}`;
const paces = [];
let spokeAt = 0;
let valuesAt = 0;

function onFrame({ time, width, height, gpuMilliseconds, frameMilliseconds }) {
  if (programSession !== session) return;
  if (waitsForFrame) {
    waitsForFrame = false;
    $("canvas").classList.remove("waiting");
    // The first frames are small. The recorded picture is better than those, but not for long.
    hidePoster(1000);
    showPicture();
  }
  if (!$("poster").hidden && width > $("canvas").clientWidth / 2) hidePoster(0);
  $("time").textContent = clock(time);
  const size = `${width} x ${height}`;
  if ($("pixels").textContent !== size) $("pixels").textContent = size;
  const now = performance.now();
  paces.push(now);
  while (paces[0] < now - 1000) paces.shift();
  if (now - spokeAt > 500) {
    spokeAt = now;
    $("rate").textContent = player.playing && paces.length > 1 ? `${paces.length - 1} fps` : "";
    $("cost").textContent = gpuMilliseconds === null ? `frame ${duration(frameMilliseconds)}` : `GPU ${duration(gpuMilliseconds)}`;
  }
  if (now - valuesAt > 500 || !player.playing) {
    valuesAt = now;
    readValues();
  }
}

// A compute shader without a texture has no picture: the page shows its buffers.
async function readValues() {
  const all = good.flatMap((p) => p.result.reflection.bindings);
  if (programSession !== session || good.some((p) => p.stage === "pixel") || all.some((b) => b.kind.type === "storage-texture")) return;
  const names = [...new Set(all.filter((b) => b.kind.type === "counter" || b.kind.writable).map((b) => b.name))];
  const lists = await Promise.all(names.map(async (name) => ({ name, ...await player.read(name) })));
  if (programSession === session) showValues(lists.filter((l) => l.kind === "buffer"));
}

function onStop(info) {
  stopped = info;
  if (info.reason === "lost") {
    player.destroy();
    gpu = player = program = programSession = null;
    $("held").hidden = true;
    showPoster();
  }
  showPicture();
  showPlaying();
}

function again() {
  // The player still has the program before a change that it refused.
  const isOther = programSession !== session || stopped?.refused;
  acted = true;
  stopped = null;
  gpuProblem = null;
  if (isOther) return compile();
  player.restart();
  player.play();
  showPicture();
  showPlaying();
}

function showPlaying() {
  const playing = !!player?.playing;
  $("play").setAttribute("aria-label", playing ? "Pause" : "Play");
  $("play").querySelector("use").setAttribute("href", playing ? "#i-pause" : "#i-play");
  if (!playing) $("rate").textContent = "";
}

const transport = {
  play() {
    if (player.playing) player.pause();
    else player.play();
  },
  step() {
    player.pause();
    player.step();
  },
  restart: () => player.restart(),
};
function press(name) {
  if (!player || !program || stopped || !session.trusted) return;
  acted = true;
  transport[name]();
  showPlaying();
}

function setScale(value) {
  $("scale").value = value;
  if (player) player.scale = value === "auto" ? "auto" : Number(value);
}

function fullScreen() {
  const stage = $("view").parentNode;
  if (document.fullscreenElement) document.exitFullscreen();
  else if (stage.requestFullscreen) stage.requestFullscreen().catch(solo);
  else solo();
}

let sleeper;
function wake() {
  const stage = $("stage");
  stage.classList.add("awake");
  clearTimeout(sleeper);
  sleeper = setTimeout(() => stage.classList.remove("awake"), 2000);
}

const solo = () => root.classList.toggle("solo");

// ---- Tabs and layout ----

const TABS = ["hlsl", "wgsl", "controls", "bindings", "about"];
let tab = look.tab;

// The tabs that the layout has. The other panels are always on the page, or not at all.
const usedTabs = () => (narrow.matches ? TABS : compare() ? TABS.slice(2)
  : TABS.filter((t) => t !== "hlsl" && (t !== "controls" || !wide.matches)));

function showTab(name) {
  if (name) {
    tab = name;
    saveLook({ tab });
  }
  const used = usedTabs();
  const now = used.includes(tab) ? tab : used[0];
  for (const t of TABS) {
    const button = $(`tab-${t}`);
    button.hidden = !used.includes(t);
    button.setAttribute("aria-selected", t === now);
    button.tabIndex = t === now ? 0 : -1;
  }
  $("source").hidden = narrow.matches && now !== "hlsl";
  $("panel-wgsl").hidden = used.includes("wgsl") && now !== "wgsl";
  $("panel-controls").hidden = used.includes("controls") ? now !== "controls" : main.classList.contains("plain");
  $("panel-bindings").hidden = now !== "bindings";
  $("panel-about").hidden = now !== "about";
  $("status").hidden = narrow.matches && now === "wgsl";
  $("files").hidden = narrow.matches && (now !== "hlsl" || session?.example.files.length < 2);
  seam.arrange(compare());
  if (name === "wgsl") requestAnimationFrame(() => seam.meet());
  showViews();
}

function setLayout(layout) {
  saveLook({ layout });
  arrange();
}

const PLACES = { x: "--split", y: "--lift" };
const placeKey = (axis) => (axis === "x" && compare() ? "compare" : axis);

function arrange() {
  root.classList.toggle("compare", look.layout === "compare" && !narrow.matches);
  for (const button of document.querySelectorAll("[data-layout]")) {
    button.setAttribute("aria-pressed", (button.dataset.layout === "compare") === compare());
  }
  for (const [axis, property] of Object.entries(PLACES)) {
    const value = look[placeKey(axis)];
    if (value === undefined) main.style.removeProperty(property);
    else main.style.setProperty(property, `${value}${axis === "x" ? "vw" : "vh"}`);
  }
  if (narrow.matches) main.append($("files"));
  else document.querySelector(".top .gap").before($("files"));
  $("panel-about")[narrow.matches ? "prepend" : "append"]($("about-wgslift"));
  showTab();
}

const split = (box, axis, measure) => splitter(box, {
  axis, get: measure,
  set(value) {
    // A small rest snaps to nothing: that closes the pane.
    const rest = axis === "x" ? innerWidth * value / 100 : innerHeight * (100 - value) / 100 - 72;
    look[placeKey(axis)] = axis === "x" && rest < 120 ? 0 : axis === "y" && rest < 90 ? 100 : value;
    arrangePlaces(axis);
  },
  reset() {
    delete look[placeKey(axis)];
    arrange();
  },
  end: () => saveLook({}),
});
function arrangePlaces(axis) {
  main.style.setProperty(PLACES[axis], `${look[placeKey(axis)]}${axis === "x" ? "vw" : "vh"}`);
  seam.moved();
}
split($("seam"), "x", () => $("seam").offsetLeft / innerWidth * 100);
split($("lift"), "y", () => $("view").offsetHeight / innerHeight * 100);

let viewTimer;
function showViews() {
  clearInterval(viewTimer);
  if ($("panel-bindings").hidden) return;
  const refresh = () => player && program && !document.hidden && refreshViews((name) => player.read(name));
  refresh();
  viewTimer = setInterval(refresh, 1000);
}

// ---- Keeping, sharing, reset ----

let keepTimer = 0;
function keepSoon() {
  clearTimeout(keepTimer);
  keepTimer = setTimeout(keepNow, 400);
}

// Gives false when nothing keeps the changes.
function keepNow() {
  clearTimeout(keepTimer);
  keepTimer = 0;
  takeTexts();
  if (session.home === "local") return keep(session);
  keepInAddress(session);
  return true;
}

async function keepInAddress(opened) {
  const hash = await linkOf(opened);
  if (opened.trusted) await trust(opened.files).catch(() => {});
  if (opened === session) history.replaceState(null, "", hash);
}

async function share() {
  const hash = await linkOf(session);
  const url = new URL(hash, location.href).href;
  const size = url.length < 200 ? "" : `, ${(url.length / 1024).toFixed(1)} KB`;
  if (!await copy($("share"), url, `Link copied${size}`)) {
    history.replaceState(null, "", hash);
    blink($("share"), "The link is in the address", "held");
  }
  if (session.trusted) trust(session.files).catch(() => {});
}

function putBack({ files, values, options }) {
  session.values = { ...values };
  session.options = { ...options };
  for (const [file, text] of Object.entries(files)) source.edit(file, text);
}

function reset() {
  const { files, values, options, example } = session;
  if (before) {
    const last = before;
    putBack(last);
    before = null;
  } else {
    const old = { files, values, options };
    putBack({ files: example.text, values: {}, options: { ...options, dialect: example.dialect, target: "webgpu", bounds_checks: true, loop_limit: null, formats: {} } });
    before = old;
  }
  clearTimeout(timer);
  if (programSession === session) {
    setValues(program, session.values);
    fillControls();
  }
  compile();
}

// ---- Options, help ----

function setTheme(theme) {
  root.dataset.theme = theme;
  saveLook({ theme });
}

function showOptionsNow() {
  if ($("options").matches(":popover-open")) return;
  showOptions({ options: session.options, free: session.free, entries, theme: look.theme ?? "", changed: isChanged(session) }, {
    change(changes) {
      session.known = false;
      Object.assign(session.options, changes);
      compile();
    },
    setTheme, reset, help: openHelp,
  });
}

const [CTRL, ALT] = /Mac|iP/.test(navigator.platform) ? ["Cmd", "Option"] : ["Ctrl", "Alt"];
const KEYS = {
  "Everywhere": [
    [`${CTRL} Enter`, "translate now, and run a stopped shader"],
    [`${CTRL} S`, "save in this browser. The page saves by itself, too"],
    ["F8, Shift F8", "next and previous message"], [`${ALT} 1 to 5`, "HLSL, WGSL, controls, bindings, about"],
    [`${ALT} P, ${ALT} C`, "picture layout, compare layout"], ["\\", "only the picture, and back"], ["?", "this list"],
  ],
  "In the editor": [
    ["Esc, then Tab", "leave the editor"], [`${CTRL} F`, "search"], [`${CTRL} /`, "comment"],
    [`${CTRL} Shift [ ]`, "fold and unfold"], [`${CTRL} Z, ${CTRL} Y`, "undo and redo"],
  ],
  "On the picture": [
    ["Space", "pause and play"], [".", "one frame"], ["0", "restart"], ["F", "full screen"],
    ["Arrows", "turn the camera"],
  ],
  "On the seam": [["Arrows", "move the border"], ["Home, End", "close one side"]],
};

function openHelp() {
  const help = $("help");
  const close = element("button", { type: "button", ariaLabel: "Close" });
  close.append(icon("close"));
  close.onclick = () => help.close();
  help.replaceChildren(
    element("header", {}, element("h2", { id: "help-title", textContent: "Keyboard" }), close),
    ...Object.entries(KEYS).flatMap(([title, keys]) => [
      element("h3", { textContent: title }),
      element("dl", {}, ...keys.flatMap(([key, text]) => [
        element("dt", { textContent: key }), element("dd", { textContent: text }),
      ])),
    ]),
  );
  help.showModal();
}

// ---- Events ----

$("run").addEventListener("click", async () => {
  session.trusted = true;
  acted = true;
  await trust(session.files).catch(() => {});
  showPicture();
  $("canvas").focus();
  run();
});
$("mine").addEventListener("click", () => openMine(openOwn()));
$("keyboard").addEventListener("click", openHelp);
$("share").addEventListener("click", share);
$("reset").addEventListener("click", reset);
$("play").addEventListener("click", () => press("play"));
$("step").addEventListener("click", () => press("step"));
$("restart").addEventListener("click", () => press("restart"));
$("full").addEventListener("click", fullScreen);
$("scale").addEventListener("change", () => setScale($("scale").value));
$("view").addEventListener("dblclick", (event) => event.target.closest(".frame") && solo());
$("stage").addEventListener("pointermove", wake);
$("problem").addEventListener("click", visit);
$("problem-back").addEventListener("click", () => goTo(-1));
$("problem-next").addEventListener("click", () => goTo(1));
$("warnings").addEventListener("click", () => {
  warningsOpen = !warningsOpen;
  message = Math.max(0, messages.findIndex((m) => m.severity !== "error"));
  showMessages();
});
$("copy").addEventListener("click", () => copy($("copy"), output.text));
$("download").addEventListener("click", () => {
  const url = URL.createObjectURL(new Blob([output.text], { type: "text/plain" }));
  element("a", { href: url, download: wgslName() }).click();
  setTimeout(() => URL.revokeObjectURL(url), 10_000);
});
$("pass").addEventListener("change", () => {
  const at = $("pass").value;
  pass = session.free ? passes.findIndex((p) => keyOf(p) === keyOf(menu[at])) : Number(at);
  if (pass < 0) {
    wanted = menu[at];
    return compile();
  }
  shownPass = null;
  const { file } = (good[pass] ?? passes[pass]);
  if (file !== source.name && source.textOf(file) !== undefined) {
    source.show(file);
    showFiles();
  }
  showOutput(false);
  mark();
});
$("options").addEventListener("toggle", showOptionsNow);
for (const button of document.querySelectorAll("[data-layout]")) {
  button.addEventListener("click", () => setLayout(button.dataset.layout));
}
for (const name of TABS) $(`tab-${name}`).addEventListener("click", () => showTab(name));
document.querySelector("[role=tablist]").addEventListener("keydown", (event) => {
  const used = usedTabs();
  const at = used.findIndex((t) => $(`tab-${t}`).getAttribute("aria-selected") === "true");
  const next = { ArrowRight: at + 1, ArrowLeft: at - 1, Home: 0, End: used.length - 1 }[event.key];
  if (next === undefined) return;
  event.preventDefault();
  const name = used[(next + used.length) % used.length];
  showTab(name);
  $(`tab-${name}`).focus();
});

// Where a key means a text and not a command.
const writes = (target) => target.closest?.("input, select, textarea, [contenteditable=true], dialog, [popover]");

addEventListener("keydown", (event) => {
  if (event.defaultPrevented || !session) return;
  const [target] = event.composedPath();
  const { key, code } = event;
  const control = event.ctrlKey || event.metaKey;
  const run = (action) => {
    event.preventDefault();
    action();
  };
  if (key === "F8") return run(() => goTo(event.shiftKey ? -1 : 1));
  if (control && key === "Enter") return run(compileNow);
  if (control && key === "s") {
    return run(() => (keepNow() ? say("good", session.home === "local" ? "Saved in this browser" : "Saved in the address")
      : say("bad", "This browser does not save it")));
  }
  if (event.altKey && !control) {
    const digit = /^Digit([1-5])$/.exec(code)?.[1];
    if (digit) {
      return run(() => {
        const name = TABS[digit - 1];
        if (name !== "hlsl" || narrow.matches) showTab(name);
        if (name === "hlsl") source.view.focus();
        else if (name === "wgsl") output.view.focus();
        else $(`panel-${name}`).focus();
      });
    }
    if (code === "KeyP") return run(() => setLayout("picture"));
    if (code === "KeyC") return run(() => setLayout("compare"));
    return;
  }
  if (control || writes(target)) return;
  if (key === "?") return run(openHelp);
  if (key === "\\") return run(solo);
  if (key === "Escape" && root.classList.contains("solo")) return run(solo);
  if (target !== $("canvas") && !document.fullscreenElement && !root.classList.contains("solo")) return;
  if (key === " " && target.closest("button")) return;
  const action = { " ": () => press("play"), ".": () => press("step"), 0: () => press("restart"), f: fullScreen }[key.toLowerCase()];
  if (action) return run(action);
  const way = { ArrowLeft: [-0.04, 0], ArrowRight: [0.04, 0], ArrowUp: [0, -0.04], ArrowDown: [0, 0.04] }[key];
  if (way && program?.usesCamera) run(() => player.turn(...way));
});

// The keyboard of a phone makes the visible part of the page lower.
let highest = 0;
let lastWidth = 0;
function fit() {
  const { width, height } = visualViewport;
  if (width !== lastWidth) [lastWidth, highest] = [width, 0];
  highest = Math.max(highest, height);
  const typing = narrow.matches && source.view.hasFocus && height < highest * 0.75;
  root.classList.toggle("typing", typing);
  root.style.setProperty("--height", typing ? `${height}px` : "100dvh");
  if (typing) scrollTo(0, 0);
}
visualViewport?.addEventListener("resize", fit);
for (const query of [narrow, wide]) query.addEventListener("change", arrange);
new ResizeObserver(() => seam.moved()).observe($("seam"));
addEventListener("hashchange", openAddress);
addEventListener("pagehide", () => keepTimer && keepNow());

// ---- Start ----

arrange();
const patience = setTimeout(() => say("", "Loading the compiler, 0.8 MB"), 400);
const compiler = loadCompiler();
try {
  index = await fetchIndex();
  fillGallery(index, ownShaders);
  await compiler.finally(() => clearTimeout(patience));
  await openAddress();
} catch (error) {
  clearTimeout(patience);
  say("bad", `${error.message}. Reload the page to try again.`);
}
