// The client of the worker. A source that hangs or traps ends the worker, not the page.
const LIMIT = 2000;
const KEPT = 48;

const failure = (kind, message) => Object.assign(new Error(message), { kind });

let worker = null;
let loaded;

function start() {
  worker = new Worker(new URL("./translator.worker.js", import.meta.url), { type: "module" });
  loaded = new Promise((done, fail) => {
    const failed = () => {
      worker = null;
      fail(failure("load", "The compiler did not load."));
    };
    worker.onerror = failed;
    worker.onmessage = ({ data }) => (data.ready ? done() : failed());
  });
}

async function ask(name, settings, source) {
  if (!worker) start();
  await loaded;
  return new Promise((done, fail) => {
    const stop = (kind, message) => {
      worker.terminate();
      worker = null;
      fail(failure(kind, message));
    };
    const timer = setTimeout(stop, LIMIT, "slow",
      `The translation took longer than ${LIMIT / 1000} s, so it stopped.`);
    worker.onmessage = ({ data }) => {
      clearTimeout(timer);
      if (data.trap) stop("trap", `wgslift stopped: ${data.error}`);
      else if (data.error) fail(failure("settings", data.error));
      else done(JSON.parse(data.result));
    };
    worker.postMessage({ name, settings, source });
  });
}

// One request at a time. The last results stay, so the same text costs nothing.
const kept = new Map();
let turn = Promise.resolve();

function call(name, settings, source) {
  const text = JSON.stringify(settings);
  const key = `${name}\n${text}\n${source}`;
  const result = kept.get(key) ?? (turn = turn.catch(() => {}).then(() => ask(name, text, source)));
  kept.delete(key);
  kept.set(key, result);
  result.catch(() => kept.delete(key));
  if (kept.size > KEPT) kept.delete(kept.keys().next().value);
  return result;
}

export const translate = (settings, source) => call("translate", settings, source);
export const entryPoints = (settings, source) => call("entryPoints", settings, source);
export const loadCompiler = () => {
  if (!worker) start();
  return loaded;
};
