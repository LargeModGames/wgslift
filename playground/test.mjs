// node test.mjs [flag of Chrome]...: opens site/ in a private headless Chrome and runs
// every example. CHROME is the path of the browser, when it is not in a usual place.
import { spawn } from "node:child_process";
import { existsSync, mkdtempSync, readFileSync, rmSync } from "node:fs";
import { createServer } from "node:http";
import { tmpdir } from "node:os";
import { extname, join } from "node:path";
import { setTimeout as sleep } from "node:timers/promises";

const site = join(import.meta.dirname, "site");
const types = {
  ".html": "text/html", ".css": "text/css", ".js": "text/javascript", ".wasm": "application/wasm",
};
const server = createServer((request, response) => {
  const path = new URL(request.url, "http://localhost").pathname;
  const file = join(site, path === "/" ? "index.html" : path);
  if (!existsSync(file)) return response.writeHead(404).end();
  response.writeHead(200, { "content-type": types[extname(file)] }).end(readFileSync(file));
}).listen(0, "127.0.0.1");
await new Promise((done) => server.once("listening", done));
const origin = `http://127.0.0.1:${server.address().port}/`;

const chrome = [
  process.env.CHROME,
  "C:/Program Files/Google/Chrome/Application/chrome.exe",
  "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome",
  "/usr/bin/google-chrome",
].find((path) => path && existsSync(path));
const profile = mkdtempSync(join(tmpdir(), "wgslift-chrome-"));
const browser = spawn(chrome, [
  "--headless=new", `--user-data-dir=${profile}`, "--remote-debugging-port=0", "--no-first-run",
  "--disable-extensions", "--disable-sync", "--disable-background-networking",
  "--disable-component-update", "--window-size=1500,900", ...process.argv.slice(2), "about:blank",
], { stdio: "ignore" });
process.on("exit", () => browser.kill());

const problems = [];
const problem = (text) => (problems.push(text), console.log(`FAIL ${text}`));

async function connect() {
  const file = join(profile, "DevToolsActivePort");
  for (let i = 0; i < 100 && !existsSync(file); i++) await sleep(100);
  const port = readFileSync(file, "utf8").split("\n")[0];
  const pages = await (await fetch(`http://127.0.0.1:${port}/json/list`)).json();
  const socket = new WebSocket(pages.find((p) => p.type === "page").webSocketDebuggerUrl);
  await new Promise((done) => (socket.onopen = done));
  const waiting = new Map();
  socket.onmessage = ({ data }) => {
    const { id, method, params, result, error } = JSON.parse(data);
    if (id) waiting.get(id)(result ?? { error });
    if (method === "Runtime.consoleAPICalled" && params.type === "error") {
      problem(`console: ${params.args.map((a) => a.value ?? a.description).join(" ")}`);
    }
    if (method === "Runtime.exceptionThrown") {
      problem(`exception: ${params.exceptionDetails.exception?.description ?? params.exceptionDetails.text}`);
    }
    if (method === "Log.entryAdded" && params.entry.level === "error") problem(`log: ${params.entry.text}`);
    if (method === "Network.requestWillBeSent" && !/^data:/.test(params.request.url)
      && !params.request.url.startsWith(origin)) problem(`request to ${params.request.url}`);
  };
  let last = 0;
  const send = (method, params = {}) => new Promise((done) => {
    waiting.set(++last, done);
    socket.send(JSON.stringify({ id: last, method, params }));
  });
  const run = async (expression) => {
    const { result, exceptionDetails } = await send("Runtime.evaluate", {
      expression, awaitPromise: true, returnByValue: true,
    });
    if (exceptionDetails) throw new Error(exceptionDetails.exception?.description);
    return result.value;
  };
  return { send, run };
}

// Runs in the page: the checks and what the preview shows.
const state = () => {
  const check = (name) => {
    const box = document.getElementById(`check-${name}`);
    return [box.dataset.state, box.querySelector("dd").textContent];
  };
  const canvas = document.getElementById("canvas");
  const { x, y, width, height } = canvas.getBoundingClientRect();
  return {
    translation: check("translation"), naga: check("naga"), browser: check("browser"),
    preview: check("preview"), clip: canvas.hidden ? null : { x, y, width, height, scale: 1 },
    changed: document.querySelectorAll("#results td span:not(.same)").length,
    messages: document.querySelectorAll("#messages button").length,
  };
};

// Runs in the page: the largest difference between two texels of a PNG in one channel.
const contrast = async (png) => {
  const bytes = Uint8Array.from(atob(png), (c) => c.charCodeAt(0));
  const image = await createImageBitmap(new Blob([bytes]));
  const context = new OffscreenCanvas(image.width, image.height).getContext("2d");
  context.drawImage(image, 0, 0);
  const { data } = context.getImageData(0, 0, image.width, image.height);
  return Math.max(...[0, 1, 2].map((c) => {
    const channel = data.filter((_, i) => i % 4 === c);
    return channel.reduce((a, b) => Math.max(a, b)) - channel.reduce((a, b) => Math.min(a, b));
  }));
};

const compute = (globals, code) =>
  `${globals}; [numthreads(8, 8, 1)] void main(uint3 id : SV_DispatchThreadID) { ${code} }`;
const pixel = (globals, value) => `${globals} float4 main() : SV_Target { return ${value}; }`;
const targets = [...Array(8).keys()];
const inputs = `texts("#controls input")`;

// A name, a stage, a source, an expression in the page after the checks, and its value.
// Each case starts with the state that the one before it leaves.
const cases = [
  ["exact numbers", "compute", compute("uint big = 4294967295; RWStructuredBuffer<float> o",
    "o[0] = 1234567; o[1] = 0.1; o[2] = big == 4294967295;"),
  `[texts("#results span").slice(0, 3), ${inputs}.at(-1)]`, [["1234567", "0.1", "1"], "4294967295"]],
  ["changes outside of the table", "compute",
    compute("RWStructuredBuffer<uint> o", "if (id.x > 5) o[20 + id.x] = 1;"),
    `texts("#results .note")[0].split(". ").at(-1)`,
    "Not in the table: 2 changed values, the first in element 26."],
  ["an array of buffers", "compute",
    compute("RWStructuredBuffer<uint> o[2]", "o[0][0] = 3; o[1][0] = 7;"),
    `texts("#tables tr td:first-child").slice(0, 2)`, ["o[0]", "o[1]"]],
  ["no result of the shader before", "pixel", pixel("float k = -3;", "k"), `texts("#results *")`, []],
  ["a slider with its value", "pixel", pixel("float k = -3;", "k"), inputs, ["-3", "-3"]],
  ["a value of the user", "pixel", pixel("float k = -3;", "k"),
    `(controls.querySelector(".slider :last-child").value = 7,
      controls.querySelector(".slider :last-child").dispatchEvent(new Event("input")), ${inputs})`,
    ["7", "7"]],
  ["another type for it", "pixel", pixel("float2 k = 2;", "k.xyxy"), inputs, ["2", "2"]],
  ["8 color targets", "pixel",
    `struct O { ${targets.map((i) => `float4 c${i} : SV_Target${i};`).join(" ")} };
    O main() { return (O)1; }`, `texts("#image option").length`, 8],
  ["an array of arrays", "pixel",
    pixel("struct L { float3 p; float r; }; cbuffer C { L l[2][3]; }", "l[1][1].r"),
    `texts("#tables .table:nth-child(2) td:is(:first-child, :last-child)")`,
    ["l", "L[2][3]", "l[0][0].p", "float3", "l[0][0].r", "float"]],
  ["a long comment", "pixel", `/* a\nfloat4 b; */ ${pixel("", "1")}`,
    `texts("#editor .text i")[0]`, "/* a\nfloat4 b; */"],
  ["a format from the menu", "compute", compute("RWTexture2D<float4> image", "image[id.xy] = 1;"),
    `(() => {
      const menu = tables.querySelector("select");
      menu.value = "rgba8unorm";
      menu.dispatchEvent(new Event("change"));
      return [menu.isConnected, document.activeElement.value];
    })()`, [false, "rgba8unorm"]],
  ["a multisampled texture", "pixel",
    pixel("Texture2DMS<float4> t; float samples() { uint w, h, n; t.GetDimensions(w, h, n); return n; }",
      "t.Load(0, 0) * samples()"), `texts("#check-preview dd")`, ["draws 512 x 288"]],
  ["a type that it does not fit", "compute",
    compute("RWTexture2D<uint4> image", "image[id.xy] = 1;"), `texts("#tables select")`, ["rgba32uint"]],
  ["the shader of the user after an example", "pixel", pixel("/* mine */", "1"),
    `(pick("lighting"), pick(""), source.value.slice(0, 10))`, "/* mine */"],
];

async function test({ send, run }) {
  for (const domain of ["Runtime", "Log", "Network", "Page"]) await send(`${domain}.enable`);
  await send("Page.navigate", { url: origin });
  const until = async (condition) => {
    for (let i = 0; i < 300; i++) {
      if (await run(condition)) return true;
      await sleep(100);
    }
    return false;
  };
  const idle = `document.querySelector("[data-state]") && !document.querySelector("[data-state=busy]")`;
  await until(idle);
  const adapter = await run(`navigator.gpu?.requestAdapter()
    .then((a) => (a ? a.info.vendor + " " + a.info.architecture : "none"))`);
  console.log(`adapter: ${adapter}`);
  const examples = await run(`[...document.querySelectorAll("#example option")].map((o) => o.value).filter(Boolean)`);
  if (examples.length < 9) problem(`only ${examples.length} examples`);
  await run(`
    globalThis.pick = (name) => {
      example.value = name;
      example.dispatchEvent(new Event("input", { bubbles: true }));
    };
    globalThis.texts = (selector) =>
      [...document.querySelectorAll(selector)].map((e) => e.value ?? e.textContent)`);
  for (const name of examples) {
    await run(`pick("${name}")`);
    if (!await until(idle)) problem(`${name}: no end after 30 s`);
    const s = await run(`(${state})()`);
    console.log(`${name}: ${[s.translation, s.naga, s.browser, s.preview].map((x) => x[1]).join(" | ")}`);
    if (name === "errors") {
      if (s.translation[0] !== "error" || s.messages < 2) problem(`${name}: no diagnostics`);
      continue;
    }
    if (s.translation[0] !== "ok") problem(`${name}: translation`);
    if (s.naga[0] !== "ok") problem(`${name}: naga`);
    if (/^not checked: this device/.test(s.browser[1])) continue; // It does not have a feature.
    if (s.browser[0] !== "ok") problem(`${name}: this browser`);
    if (name === "transform") continue; // A vertex shader has no preview.
    if (s.preview[0] !== "ok") problem(`${name}: preview`);
    if (s.clip) {
      const { data } = await send("Page.captureScreenshot", { clip: s.clip });
      const difference = await run(`(${contrast})("${data}")`);
      if (difference < 32) problem(`${name}: the image has one color`);
    } else if (!s.changed) problem(`${name}: no value changed`);
  }
  for (const [name, shaderStage, code, expression, expected] of cases) {
    // The button translates without a delay.
    await run(`stage.value = "${shaderStage}"; dialect.value = "d3d11";
      source.value = ${JSON.stringify(code)}; again.click()`);
    if (!await until(idle)) problem(`${name}: no end after 30 s`);
    const { translation, browser } = await run(`(${state})()`);
    if (translation[0] !== "ok" || browser[0] === "error") problem(`${name}: ${translation}, ${browser}`);
    const value = JSON.stringify(await run(expression));
    if (value !== JSON.stringify(expected)) problem(`${name}: ${value}`);
  }
  // A link that holds no shader.
  await run(`location.hash = "shader=q64FAA"; new Promise((done) => setTimeout(done, 500))`);
  const [, text] = (await run(`(${state})()`)).translation;
  if (!text.startsWith("The link is not complete")) problem(`a wrong link: ${text}`);
}

let session;
try {
  await Promise.race([
    connect().then((it) => test((session = it))),
    sleep(180_000, null, { ref: false }).then(() => problem("no end after 180 s")),
  ]);
} catch (error) {
  problem(error.stack);
}
const closed = new Promise((done) => browser.once("exit", done));
if (session) session.send("Browser.close");
else browser.kill();
await Promise.race([closed, sleep(10_000).then(() => browser.kill())]);
server.close();
rmSync(profile, { recursive: true, force: true, maxRetries: 20, retryDelay: 200 });
console.log(problems.length ? `${problems.length} problems` : "ok");
process.exit(problems.length ? 1 : 0);
