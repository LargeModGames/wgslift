// node tools/poster.mjs [options] <example>... [-- flag of Chrome...]
//
// Draws examples in a private headless Chrome, at the time `still` of their JSON.
//   --size 640x360     The size of the picture
//   --out <file>       Where to write it (default: web/examples/<example>/poster.webp).
//                      `%` stands for the example, and a clip adds a number
//   --time <seconds>   Another time
//   --set <path>=<n>   A parameter; `,` between the parts of a vector
//   --camera <pitch>,<yaw>,<distance>
//   --mouse <x>,<y>[,1]
//   --smooth <n>       Draw it n times as large and shrink it (default: 2)
//   --settle <n>       The frames in the mean of a still picture (default: 64)
//   --clip <frames>,<per second>
//   --limit <seconds>  For one example (default: 120)
//   --no-loop-limit    Without the limit for loops that the page sets
//   --pkg <folder>     The WebAssembly module (default: site/pkg)
// CHROME is the path of the browser, when it is not in a usual place.
import { spawn } from "node:child_process";
import { existsSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { createServer } from "node:http";
import { tmpdir } from "node:os";
import { extname, join, normalize } from "node:path";
import { setTimeout as sleep } from "node:timers/promises";
import { parseArgs } from "node:util";

const all = process.argv.slice(2);
const split = all.indexOf("--");
const text = { type: "string" };
const { values: options, positionals: examples } = parseArgs({
  args: split < 0 ? all : all.slice(0, split), allowPositionals: true,
  options: {
    size: { ...text, default: "640x360" }, out: text, time: text, camera: text, mouse: text,
    set: { ...text, multiple: true, default: [] }, settle: { ...text, default: "64" },
    smooth: { ...text, default: "2" },
    clip: { ...text, default: "1,30" }, limit: { ...text, default: "120" }, pkg: text,
    "no-loop-limit": { type: "boolean" },
  },
});
const list = (value, by = ",") => value?.split(by).map(Number);
const root = join(import.meta.dirname, "..");
const out = options.out ?? join(root, "web/examples/%/poster.webp");
const [frames, fps] = list(options.clip);
const request = {
  size: list(options.size, "x"), time: options.time && +options.time, camera: list(options.camera),
  mouse: list(options.mouse), settle: +options.settle, smooth: +options.smooth, clip: { frames, fps },
  values: Object.fromEntries(options.set.map((s) => s.split("=")).map(([k, v]) => [k, list(v)])),
  loops: !options["no-loop-limit"], type: `image/${extname(out).slice(1)}`, quality: 0.86,
};

const types = { ".html": "text/html", ".js": "text/javascript", ".wasm": "application/wasm", ".json": "application/json" };
const pkg = options.pkg ?? join(root, "site/pkg");
const server = createServer((req, response) => {
  const path = normalize(new URL(req.url, "http://localhost").pathname).replaceAll("\\", "/").slice(1);
  const file = path.startsWith("pkg/") ? join(pkg, path.slice(4)) : path.startsWith("web/") ? join(root, path)
    : join(import.meta.dirname, "poster.html");
  if (!existsSync(file)) return response.writeHead(404).end();
  response.writeHead(200, { "content-type": types[extname(file)] ?? "text/plain" }).end(readFileSync(file));
}).listen(0, "127.0.0.1");
await new Promise((done) => server.once("listening", done));

const chrome = [
  process.env.CHROME,
  "C:/Program Files/Google/Chrome/Application/chrome.exe",
  "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome",
  "/usr/bin/google-chrome",
].find((path) => path && existsSync(path));
const profile = mkdtempSync(join(tmpdir(), "wgslift-poster-"));
const browser = spawn(chrome, [
  "--headless=new", `--user-data-dir=${profile}`, "--remote-debugging-port=0", "--no-first-run",
  "--disable-extensions", "--disable-sync", "--disable-background-networking", "--mute-audio",
  "--disable-component-update", `--window-size=${request.size.map((n) => n + 200)}`,
  ...(split < 0 ? [] : all.slice(split + 1)), "about:blank",
], { stdio: "ignore" });
process.on("exit", () => browser.kill());

let failed = false;
let send;
try {
  const file = join(profile, "DevToolsActivePort");
  for (let i = 0; i < 200 && !existsSync(file); i++) await sleep(100);
  const port = readFileSync(file, "utf8").split("\n")[0];
  const pages = await (await fetch(`http://127.0.0.1:${port}/json/list`)).json();
  const socket = new WebSocket(pages.find((p) => p.type === "page").webSocketDebuggerUrl);
  await new Promise((done) => (socket.onopen = done));
  const waiting = new Map();
  socket.onmessage = ({ data }) => {
    const { id, method, params, result } = JSON.parse(data);
    waiting.get(id)?.(result);
    if (method === "Runtime.exceptionThrown") console.log(params.exceptionDetails.exception?.description);
    if (method === "Runtime.consoleAPICalled") console.log(...params.args.map((a) => a.value ?? a.description));
    if (method === "Log.entryAdded") console.log(params.entry.text);
  };
  let last = 0;
  send = (method, params = {}) => new Promise((done) => {
    waiting.set(++last, done);
    socket.send(JSON.stringify({ id: last, method, params }));
  });
  for (const domain of ["Runtime", "Log", "Page"]) await send(`${domain}.enable`);
  await send("Page.navigate", { url: `http://127.0.0.1:${server.address().port}/` });
  for (let i = 0; i < 100; i++) {
    const { result } = await send("Runtime.evaluate", { expression: "typeof poster" });
    if (result.value === "function") break;
    await sleep(100);
  }
  for (const id of examples) {
    const { result, exceptionDetails } = await Promise.race([
      send("Runtime.evaluate", {
        expression: `poster(${JSON.stringify(id)}, ${JSON.stringify(request)})`,
        awaitPromise: true, returnByValue: true,
      }),
      sleep(options.limit * 1000).then(() => { throw new Error(`${id}: no end after ${options.limit} s`); }),
    ]);
    const { images = [], log } = result.value ?? { log: [exceptionDetails.exception?.description] };
    console.log(`${id}: ${log.join("\n")}`);
    failed ||= !images.length;
    images.forEach((image, i) => {
      const number = images.length > 1 ? `-${String(i).padStart(3, "0")}` : "";
      const path = out.replace("%", id);
      writeFileSync(path.slice(0, -extname(path).length) + number + extname(path), image, "base64");
    });
  }
} catch (error) {
  failed = true;
  console.log(error.stack);
}
const closed = new Promise((done) => browser.once("exit", done));
if (send) send("Browser.close");
else browser.kill();
await Promise.race([closed, sleep(10_000).then(() => browser.kill())]);
server.close();
rmSync(profile, { recursive: true, force: true, maxRetries: 20, retryDelay: 200 });
process.exit(failed ? 1 : 0);
