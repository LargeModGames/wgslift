// node test.mjs [flag of Chrome]...: opens site/ in a private headless Chrome and uses the
// page as a visitor does. Without an adapter for WebGPU it checks what works then.
// CHROME is the path of the browser, when it is not in a usual place, SITE another folder
// than site/, and SHOTS a folder for pictures of the page.
import { spawn } from "node:child_process";
import { existsSync, mkdtempSync, readFileSync, readdirSync, rmSync, writeFileSync } from "node:fs";
import { createServer } from "node:http";
import { tmpdir } from "node:os";
import { extname, join } from "node:path";
import { setTimeout as sleep } from "node:timers/promises";
import { deflateRawSync, gzipSync } from "node:zlib";

const site = process.env.SITE ?? join(import.meta.dirname, "site");
const types = {
  ".html": "text/html", ".css": "text/css", ".js": "text/javascript", ".wasm": "application/wasm",
  ".json": "application/json", ".svg": "image/svg+xml", ".webp": "image/webp", ".woff2": "font/woff2",
};
const server = createServer((request, response) => {
  const path = new URL(request.url, "http://localhost").pathname;
  const file = join(site, path === "/" ? "index.html" : path);
  if (!existsSync(file)) return response.writeHead(404).end();
  response.writeHead(200, { "content-type": types[extname(file)] ?? "text/plain" }).end(readFileSync(file));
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
const same = (name, value, expected) => {
  if (JSON.stringify(value) !== JSON.stringify(expected)) {
    problem(`${name}: ${JSON.stringify(value)}, expected ${JSON.stringify(expected)}`);
  }
};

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
    if (method === "Log.entryAdded" && params.entry.level === "error") {
      problem(`log: ${params.entry.text} ${params.entry.url ?? ""}`);
    }
    if (method === "Network.requestWillBeSent" && /^(http|ws)/.test(params.request.url)
      && !params.request.url.startsWith(origin)) problem(`request to ${params.request.url}`);
  };
  let last = 0;
  const send = (method, params = {}) => new Promise((done) => {
    waiting.set(++last, done);
    socket.send(JSON.stringify({ id: last, method, params }));
  });
  const run = async (expression) => {
    const { result, exceptionDetails } = await send("Runtime.evaluate", {
      expression, awaitPromise: true, returnByValue: true, userGesture: true,
    });
    if (exceptionDetails) throw new Error(`${exceptionDetails.exception?.description} in ${expression}`);
    return result.value;
  };
  return { send, run };
}

// ---- In the page ----

// Before each load. `mode` takes WebGPU or its adapter away.
const prepare = (mode, storage) => `{
  globalThis.devices = [];
  if (${JSON.stringify(mode)} === "no-webgpu") delete Navigator.prototype.gpu;
  else if (${JSON.stringify(mode)} === "no-adapter") {
    if (globalThis.GPU) GPU.prototype.requestAdapter = async () => null;
  } else if (globalThis.GPUAdapter) {
    const { requestDevice } = GPUAdapter.prototype;
    GPUAdapter.prototype.requestDevice = async function (...settings) {
      const device = await requestDevice.apply(this, settings);
      devices.push(device);
      return device;
    };
  }
  if (location.protocol === "http:" && ${JSON.stringify(storage)}) {
    localStorage.clear();
    for (const [key, value] of Object.entries(${JSON.stringify(storage)})) {
      localStorage.setItem("wgslift:" + key, JSON.stringify(value));
    }
  }
  addEventListener("securitypolicyviolation", (e) =>
    console.error(e.violatedDirective, e.sourceFile, e.lineNumber, e.columnNumber, e.sample, e.target.outerHTML));
  if (globalThis.GPUQueue) {
    const { onSubmittedWorkDone } = GPUQueue.prototype;
    GPUQueue.prototype.onSubmittedWorkDone = async function () {
      await onSubmittedWorkDone.call(this);
      if (globalThis.slow) await new Promise((done) => setTimeout(done, 1500));
    };
  }
  globalThis.$ = (selector) => document.querySelector(selector);
  globalThis.texts = (selector) => [...document.querySelectorAll(selector)].map((e) => e.value ?? e.textContent);
  globalThis.shown = (selector) => !!$(selector)?.checkVisibility();
}`;

// The largest difference between two texels of a PNG in one channel.
const difference = async (png) => {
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

// What the line under the picture cuts, now and with its longest text.
const strip = () => {
  const [notice, transport] = [$("#notice"), $("#transport")];
  const cut = () => [...notice.children].filter((e) => {
    const [box, bar] = [e.getBoundingClientRect(), $(".bar").getBoundingClientRect()];
    return e.checkVisibility() && (e.scrollHeight > e.clientHeight + 1 || box.top < bar.top || box.bottom > bar.bottom
      || box.left < bar.left || box.right > bar.right || bar.bottom > innerHeight);
  }).map((e) => `"${e.textContent}"`);
  const list = cut();
  const before = [[...notice.childNodes], notice.hidden, transport.hidden];
  const text = document.createElement("p");
  text.textContent = "Recorded picture. The graphics card is there, but the browser cannot use it. A restart of the browser can help.";
  const buttons = ["Run at half size", "Run again"].map((name) => Object.assign(document.createElement("button"), { textContent: name }));
  notice.replaceChildren(text, ...buttons);
  [notice.hidden, transport.hidden] = [false, true];
  list.push(...cut());
  notice.replaceChildren(...before[0]);
  [, notice.hidden, transport.hidden] = before;
  return list;
};

// The pairs of colors with a contrast below 4.5 for a text, or below 3 for a mark.
const contrast = () => {
  const context = new OffscreenCanvas(1, 1).getContext("2d");
  const { style } = document.body;
  const light = (name) => {
    style.color = `var(--${name})`;
    context.fillStyle = getComputedStyle(document.body).color;
    context.fillRect(0, 0, 1, 1);
    const [r, g, b] = [...context.getImageData(0, 0, 1, 1).data].map((x) => x / 255)
      .map((x) => (x <= 0.04045 ? x / 12.92 : ((x + 0.055) / 1.055) ** 2.4));
    return 0.2126 * r + 0.7152 * g + 0.0722 * b;
  };
  const pairs = [
    ["text code muted lamp warn error", "void bench raised", 4.5],
    ["code comment keyword type number lamp", "bench lit lit-new wrong", 4.5],
    ["code comment keyword type number lamp", "select", 3],
    ["number-line", "bench lit", 4.5], ["edge thread", "void bench", 3],
  ];
  return pairs.flatMap(([texts, grounds, least]) => texts.split(" ").flatMap((text) =>
    grounds.split(" ").map((ground) => {
      const [high, low] = [light(text), light(ground)].sort((a, b) => b - a);
      return [text, ground, Math.round((high + 0.05) / (low + 0.05) * 100) / 100, least];
    }))).filter(([, , ratio, least]) => ratio < least);
};

// ---- The files ----

function weigh() {
  const list = (folder) => readdirSync(join(site, folder), { recursive: true })
    .map((name) => join(folder, String(name))).filter((name) => extname(name));
  const size = (names) => names.reduce((sum, name) => sum + gzipSync(readFileSync(join(site, name)), { level: 9 }).length, 0);
  const own = size(list("js"));
  const wasm = size(["pkg/wgslift_playground_bg.wasm"]);
  const all = own + wasm + size(["index.html", ...list("css"), ...list("vendor"), ...list("fonts").filter((n) => /2$/.test(n))]);
  console.log(`gzip: own JavaScript ${own}, module ${wasm}, all without examples ${all} bytes`);
  // The engine has its own budget.
  const page = size(list("js").filter((name) => !/gpu/.test(name)));
  if (page > 40_000) problem(`the JavaScript of the page has ${page} bytes`);
  const [, preview] = /"og:image" content="https:\/\/largemodgames.github.io\/wgslift\/(.+?)"/.exec(readFileSync(join(site, "index.html"), "utf8"));
  if (readFileSync(join(site, preview)).length > 200_000) problem("the picture for links has more than 200 KB");
  const told = /Loading the compiler, ([\d.]+) MB/.exec(readFileSync(join(site, "js/main.js"), "utf8"))[1];
  if (Math.abs(told - wasm / 1e6) > 0.1) problem(`the page says ${told} MB for the module of ${wasm} bytes`);
}

// ---- The tests ----

const pack = (value) => deflateRawSync(JSON.stringify(value)).toString("base64url");
const free = (source, options) => ({ files: { "shader.hlsl": source }, values: {}, options });
const PIXEL = "float4 main(float4 p : SV_Position) : SV_Target { return float4(frac(p.xy / 64), 0.5, 1); }";
const PAIR = `struct V { float4 p : SV_Position; float2 uv : TEXCOORD0; };
V VSMain(float3 p : POSITION, float2 uv : TEXCOORD0) { V v; v.p = float4(p, 1); v.uv = uv; return v; }
float4 PSMain(V v) : SV_Target { return float4(v.uv, 0, 1); }`;
const compute = (globals, code) =>
  `${globals}; [numthreads(8, 8, 1)] void main(uint3 id : SV_DispatchThreadID) { ${code} }`;

async function test({ send, run }) {
  for (const domain of ["Runtime", "Log", "Network", "Page"]) await send(`${domain}.enable`);
  const until = async (name, condition) => {
    for (let i = 0; i < 300; i++) {
      if (await run(condition)) return true;
      await sleep(100);
    }
    problem(`${name}: no \`${condition}\` after 30 s`);
    return false;
  };
  let script;
  // Opens the page. `storage` null keeps what the browser has.
  const open = async (hash = "", { mode = "", storage = {} } = {}) => {
    if (script) await send("Page.removeScriptToEvaluateOnNewDocument", { identifier: script });
    ({ identifier: script } = await send("Page.addScriptToEvaluateOnNewDocument", { source: prepare(mode, storage) }));
    await send("Page.navigate", { url: "about:blank" });
    await send("Page.navigate", { url: origin + hash });
    await until(`open ${hash}`, `!!globalThis.$?.("#translated")?.className`);
  };
  const size = (width, height) => send("Emulation.setDeviceMetricsOverride",
    { width, height, deviceScaleFactor: 1, mobile: width < 800 });
  const picture = async () => {
    const clip = await run(`(({ x, y, width, height }) => ({ x, y, width, height, scale: 1 }))($("#canvas").getBoundingClientRect())`);
    return (await send("Page.captureScreenshot", { clip })).data;
  };
  const shot = async (name) => process.env.SHOTS && writeFileSync(join(process.env.SHOTS, `${name}.png`),
    Buffer.from((await send("Page.captureScreenshot")).data, "base64"));
  const press = async (key, modifiers = 0, code = key) => {
    const keyCode = { Tab: 9, Enter: 13, Escape: 27, " ": 32, F8: 119, ArrowRight: 39, ArrowDown: 40 }[key]
      ?? key.toUpperCase().charCodeAt(0);
    const event = { key, code, modifiers, windowsVirtualKeyCode: keyCode };
    const text = key === "Enter" ? { text: "\r" } : key.length === 1 && !(modifiers & 7) ? { text: key } : {};
    await send("Input.dispatchKeyEvent", { type: text.text ? "keyDown" : "rawKeyDown", ...event, ...text });
    await send("Input.dispatchKeyEvent", { type: "keyUp", ...event });
  };
  const [ALT, CTRL, SHIFT] = [1, process.platform === "darwin" ? 4 : 2, 8];
  const write = async (text) => {
    await run(`$("#source").shadowRoot.querySelector(".cm-content").focus()`);
    await send("Input.insertText", { text });
  };
  const paste = (text) => run(`{
    const clipboardData = new DataTransfer();
    clipboardData.setData("text/plain", ${JSON.stringify(text)});
    $("#source").shadowRoot.activeElement.dispatchEvent(new ClipboardEvent("paste", { clipboardData, bubbles: true, cancelable: true }));
  }`);
  const good = `$("#translated").className === "good"`;
  const runs = `!$("#canvas").matches(".waiting") && shown("#transport") && $("#time").textContent !== "00:00.0"`;

  await size(1440, 900);
  await open();
  await until("translate", good);
  const gpu = await run(`navigator.gpu?.requestAdapter().then((a) => (a ? a.info.vendor + " " + a.info.architecture : ""))`);
  console.log(`adapter: ${gpu || "none"}`);

  // The layout at each width.
  for (const [width, height] of [[1440, 900], [1024, 768], [768, 1024], [390, 844], [320, 568], [844, 390], [932, 430]]) {
    await size(width, height);
    // A phone has no Compare layout, also when the look of the user has it.
    await open("", { storage: { look: { layout: width < 1000 ? "compare" : "picture" } } });
    await until(`${width}: the picture`, gpu ? runs : `shown("#poster") && shown("#notice")`);
    const tabs = await run(`[...document.querySelectorAll("[role=tab]")].filter((t) => t.checkVisibility()).map((t) => t.id)`);
    const layouts = width < 1000 ? ["picture"] : ["picture", "compare"];
    for (const layout of layouts) {
      if (layout === "compare") await run(`$("[data-layout=compare]").click()`);
      for (const tab of tabs) {
        await run(`$("#${tab}").checkVisibility() && $("#${tab}").click()`);
        await sleep(60);
        const [wide, bottom, right] = await run(`(() => {
          const { bottom, right, width } = $(".frame").getBoundingClientRect();
          return [document.documentElement.scrollWidth, width ? bottom : Infinity, right];
        })()`);
        if (wide > width) problem(`${width} ${layout} ${tab}: the page is ${wide} px wide`);
        if (bottom > height || right > width) problem(`${width} ${layout} ${tab}: the picture ends at ${right}, ${bottom}`);
      }
      await run(`$("#${tabs[0]}").checkVisibility() && $("#${tabs[0]}").click()`);
      await sleep(200);
      await shot(`${width}-${layout}`);
      const cut = await run(`(${strip})()`);
      if (cut.length) problem(`${width} ${layout}: the line under the picture cuts ${cut.join(" and ")}`);
    }
  }
  await size(1440, 900);

  // The colors of both themes. Without a choice the system says which one.
  for (const theme of ["dark", "light"]) {
    await send("Emulation.setEmulatedMedia", { features: [{ name: "prefers-color-scheme", value: theme }] });
    const ground = `getComputedStyle(document.body).backgroundColor`;
    await open();
    const system = await run(ground);
    await open("", { storage: { look: { theme: theme === "dark" ? "light" : "dark" } } });
    if (await run(ground) === system) problem(`${theme}: the theme that the user chose does not win`);
    await open("", { storage: { look: { theme } } });
    same(`${theme}: the theme of the system`, system, await run(ground));
    for (const [text, behind, ratio] of await run(`(${contrast})()`)) {
      problem(`${theme}: --${text} on --${behind} has a contrast of ${ratio}`);
    }
  }
  await send("Emulation.setEmulatedMedia", { features: [] });

  // All examples.
  const examples = await run(`fetch("examples/index.json").then((r) => r.json()).then((l) => l.map((e) => e.id))`);
  for (const id of examples) {
    await open(`#e=${id}`);
    if (id === "errors") {
      // Its mistakes are there on purpose.
      await until(id, `$("#translated").className === "bad" && shown("#strip")`);
      same("the messages of an example", await run(`[$(".steps span").textContent, shown("#no-wgsl")]`), ["1 of 3", true]);
      await shot(id);
      continue;
    }
    if (!await until(id, good)) continue;
    const [title, wgsl] = await run(`[$("#pick").innerText, $("#length").textContent]`);
    if (!/\d+ lines/.test(wgsl)) problem(`${id}: no WGSL`);
    if (!gpu) continue;
    await until(id, `${runs} || shown("#notice")`);
    const text = await run(`$("#notice").innerText`);
    console.log(`${id}: ${title}, ${await run(`$("#status").innerText.replaceAll("\\n", ", ")`)} ${text}`);
    if (text) {
      const slow = gpu.includes("swiftshader") && text.startsWith("One frame took");
      if (!slow && !/does not have it|draws nothing/.test(text)) problem(`${id}: ${text}`);
      continue;
    }
    await sleep(500);
    if (!await run(`shown("#values table")`) && await run(`(${difference})("${await picture()}")`) < 32) {
      problem(`${id}: the picture has one color`);
    }
  }

  // An error keeps the picture and the last WGSL. Undo brings all back.
  await open(`#e=${examples[0]}`);
  if (gpu) await until("run", runs);
  await write("nope nope;");
  await until("an error", `$("#translated").className === "bad" && shown("#strip")`);
  same("the place of an error", await run(`$("#problem b").textContent.split(":")[0]`), "1");
  same("the old WGSL", await run(`[!!$("#output").shadowRoot.querySelector(".stale"), $("#length").textContent, $("#copy").disabled]`),
    [true, "last good WGSL", true]);
  if (gpu) {
    same("last good frame", await run(`shown("#held")`), true);
    if (await run(`(${difference})("${await picture()}")`) < 32) problem("an error clears the picture");
  }
  await shot("error");
  await press("z", CTRL);
  await until("undo", good);
  same("no message", await run(`shown("#strip")`), false);

  // Only the keyboard.
  await press("Escape");
  await press("Tab");
  same("Escape and Tab leave the editor", await run(`document.activeElement.id !== "source"`), true);
  await press("4", ALT, "Digit4");
  same("Alt 4", await run(`[shown("#panel-bindings"), document.activeElement.id]`), [true, "panel-bindings"]);
  await press("c", ALT, "KeyC");
  same("Alt C", await run(`document.documentElement.classList.contains("compare")`), true);
  await press("p", ALT, "KeyP");
  await press("?", SHIFT, "Slash");
  same("the list of keys", await run(`$("#help").open`), true);
  await press("Escape");
  await run(`$("#pick").focus()`);
  await press("Enter");
  same("the gallery", await run(`shown("#gallery")`), true);
  await shot("gallery");
  await run(`$("#gallery a[aria-current=true]").focus()`);
  await press("ArrowDown");
  await press("Enter");
  await until("another example", `location.hash === "#e=${examples[1]}" && !shown("#gallery")`);

  // Links. A shader from a link does not run before the click.
  const link = `#s=${pack(free(PIXEL, { stage: "pixel" }))}`;
  await open(link);
  await until("a link", good);
  await sleep(600);
  same("a link asks", await run(`[shown("#ask"), devices.length, texts("#transport button:enabled")]`), [true, 0, []]);
  await shot("link");
  await run(`$("#run").click()`);
  same("after the click", await run(`shown("#ask")`), false);
  if (gpu) await until("the click runs it", runs);
  await open(link, { storage: null });
  same("the next time", await run(`shown("#ask")`), false);
  await open(`#shader=${pack({ stage: "pixel", dialect: "d3d11", entry: "main", target: "webgpu", bounds_checks: true, loop_limit: null, source: PIXEL })}`);
  await until("an old link", good);
  same("an old link", await run(`[shown("#ask"), $("#open-options").innerText.trim()]`), [true, "Direct3D 11, pixel"]);
  await open(`#example=${examples[1]}`);
  same("an old link of an example", await run(`[shown("#ask"), $("#gallery [aria-current=true]").getAttribute("href")]`),
    [false, `#e=${examples[1]}`]);
  await open("#s=q64FAA");
  same("a wrong link", await run(`$("#translated").textContent`), "There is no shader in this link, so this is an example.");

  // The guides link to #own: a paste works there at once.
  await open("#own");
  await until("#own", good);
  same("the focus of #own", await run(`document.activeElement.id`), "source");

  // A paste takes the place of the template, and a new shader does not take the paste away.
  await open();
  await run(`$("#mine").click()`);
  await until("Your HLSL", `location.hash === "#own" && ${good}`);
  await paste(PAIR);
  const pair = `$("#translated").textContent.startsWith("Translated 2 entry points")`;
  await until("a vertex and a pixel shader", pair);
  if (gpu) await until("the two run together", `$("#browser").textContent.startsWith("WebGPU built it")`);
  await shot("pair");
  for (const [name, state] of [["New pixel shader", `${good} && !${pair}`], ["Continue the one before", pair]]) {
    await run(`$("#pick").click(); [...document.querySelectorAll(".own button")].find((b) => b.textContent === "${name}").click()`);
    await until(name, state);
  }
  await press("a", CTRL, "KeyA");
  await paste(PAIR.replace("PSMain(V v)", "PSMain(float4 v : COLOR)").replace("float4(v.uv, 0, 1)", "v"));
  await until("two that do not fit", `${good} && !${pair}`);
  same("the pixel shader goes first", await run(`[$("#pass").options.length, $("#pass").selectedOptions[0].text]`), [2, "PSMain"]);

  // HLSL that WGSL cannot express is no mistake of the user.
  await open("#own", { storage: { own: free(`Texture2D t; SamplerState s;
float4 main(float2 uv : TEXCOORD0) : SV_Target { uint status; return t.Sample(s, uv, int2(0, 0), 0.5, status); }`, {}) } });
  await until("not supported", `$("#translated").className === "doubt" && shown("#strip")`);
  same("the label", await run(`[$("#translated").textContent, $("#problem b").textContent.split(", ")[1], !!$("#files .wrong")]`),
    ["1 not supported", "not supported", false]);

  // Without WebGPU.
  for (const [mode, text] of [["no-webgpu", "This browser has no WebGPU"], ["no-adapter", "no graphics card"]]) {
    await open("", { mode });
    await until(mode, `shown("#notice")`);
    same(mode, await run(`[shown("#poster"), $("#notice").innerText.includes("${text}"), $("#translated").className]`),
      [true, true, "good"]);
    await shot(mode);
  }
  if (!gpu) return;

  // Step, restart, and the same picture again.
  await open("#own", { storage: { own: free(`float time; ${PIXEL.replace("0.5", "frac(time)")}`, {}) } });
  await until("play", runs);
  const time = () => run(`$("#time").textContent`);
  await run(`$("#play").click()`);
  await sleep(200);
  const still = await time();
  await sleep(300);
  same("pause", await time(), still);
  const restart = async () => {
    await run(`$("#restart").click()`);
    for (let i = 0; i < 7; i++) {
      await run(`$("#step").click()`);
      await sleep(50);
    }
    await sleep(200);
    return picture();
  };
  await run(`$("#scale").value = "0.5"; $("#scale").dispatchEvent(new Event("change"))`);
  const first = await restart();
  same("7 steps of 1/60 s", await time(), "00:00.1");
  if (await restart() !== first) problem("restart gives another picture");

  // The numbers of a buffer in the Bindings panel.
  await open("#e=prefix-sum");
  await until("prefix-sum", runs);
  await run(`$("#tab-bindings").click(); $("[data-name=totals] .numbers summary").click()`);
  await until("the numbers of a buffer", `texts("[data-name=totals] .numbers tbody tr").length === 64`);
  const totals = (await run(`texts("[data-name=totals] .numbers td:nth-child(2)")`)).map(Number);
  if (!totals.at(-1) || totals.some((n, i) => n < (totals[i - 1] ?? 0))) problem(`the running totals are ${totals}`);
  await shot("numbers");

  // A change that is too slow does not take the place of the program before it.
  await open("#own", { storage: { own: free(`float4 main(float2 uv : TEXCOORD0) : SV_Target
{
#ifdef CHANGED
    return float4(uv, 0, 1);
#endif
    return 0.5;
}`, {}) } });
  await until("the first text", runs);
  await run(`$("#play").click()`);
  await sleep(500);
  await run("slow = true");
  await write("#define CHANGED\n");
  const refused = `$("#notice").innerText.includes("so the change does not run")`;
  await until("a slow change", refused);
  if (await run(`(${difference})("${await picture()}")`) >= 32) problem("a slow change takes the place of the program before it");
  await run("slow = false");
  await run(`$("#notice button").click()`);
  await until("the change", `!shown("#notice") && ${good}`);
  await sleep(500);
  if (await run(`(${difference})("${await picture()}")`) < 32) problem("Run again does not run the change");

  // The user chooses the format of a texture that the shader writes.
  await open("#own", { storage: { own: free(compute("RWTexture2D<float4> image", "image[id.xy] = float4(id.xy / 64.0, 0, 1);"), {}) } });
  await until("a texture", runs);
  await run(`$("#tab-bindings").click()`);
  await run(`$("#panel-bindings select").value = "rgba16float"; $("#panel-bindings select").onchange()`);
  await until("a format", `$("#output").shadowRoot.textContent.includes("rgba16float") && ${good}`);
  await sleep(500);
  same("the format", await run(`[$("#panel-bindings select")?.value, shown("#notice")]`), ["rgba16float", false]);

  // The options of the user are in the WGSL also after WebGPU has built it.
  await open("#own", { storage: { own: free(`float4 main(float2 uv : TEXCOORD0) : SV_Target
{
    for (int i = 0; i < 3; i++) uv = frac(uv * 2);
    return float4(uv, 0, 1);
}`, { loop_limit: 4321 }) } });
  await until("a shader with a limit", runs);
  same("the loop limit", await run(`$("#output").shadowRoot.textContent.includes("4321u")`), true);

  // The numbers of a compute shader, exact.
  await open("#own", { storage: { own: free(compute("uint big = 4294967295; RWStructuredBuffer<float> o",
    "o[0] = 1234567; o[1] = 0.1; o[2] = big == 4294967295;"), {}) } });
  await until("values", `shown("#values table")`);
  same("exact numbers", await run(`[texts("#values td:nth-child(2)").slice(0, 3), texts("#panel-controls input").at(0)]`),
    [["1234567", "0.1", "1"], "4294967295"]);
  await shot("values");

  // The device goes away. Nothing starts again before the click.
  await open();
  await until("run", runs);
  await run(`devices[0].destroy()`);
  await until("lost", `$("#notice").innerText.startsWith("The graphics device was lost.")`);
  same("the poster after a loss", await run(`shown("#poster")`), true);
  await write("/**/");
  await sleep(800);
  same("nothing starts by itself", await run(`devices.length`), 1);
  await run(`$("#notice button").click()`);
  await until("run again", `devices.length === 2 && shown("#transport")`);
}

let session;
try {
  weigh();
  await Promise.race([
    connect().then((it) => test((session = it))),
    sleep(900_000, null, { ref: false }).then(() => problem("no end after 900 s")),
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
