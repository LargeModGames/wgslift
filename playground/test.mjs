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
  for (const name of examples) {
    await run(`example.value = "${name}"; example.dispatchEvent(new Event("input", { bubbles: true }))`);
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
